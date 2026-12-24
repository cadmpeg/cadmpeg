// SPDX-License-Identifier: Apache-2.0
//! The x axis of a plane, an axis or a joint whose source states none.
//!
//! A neutral carrier whose source states no x axis takes
//! [`UnitVector3::derived_reference`]. The constants of [`ReferenceRule`] are
//! the sources that have a rule of their own.

use super::UnitVector3;
use crate::math::Vector3;

/// The model axis that a rule starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seed {
    /// The axis with the smallest component along the normal, the first one
    /// of equals.
    LeastAligned,
    /// Model x, or model y where the x component of the normal reaches
    /// [`NEAR_X`].
    XUnlessNear,
}

/// How a rule brings its seed into the plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Square {
    /// The seed less its part along the normal.
    Projected,
    /// The normal cross the seed.
    NormalCrossSeed,
    /// The seed cross the normal.
    SeedCrossNormal,
}

/// The x component of a unit normal from which [`Seed::XUnlessNear`] starts
/// at model y.
const NEAR_X: f64 = 0.9;

/// The rule by which a source derives the x axis of a plane, an axis or a
/// joint for which it states none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferenceRule {
    seed: Seed,
    square: Square,
}

impl ReferenceRule {
    /// A datum plane or axis of an Alibre part. The rule gives +x for +z.
    pub const ALIBRE_DATUM: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// A plane surface of an ACIS save that states no `u` vector. The rule
    /// gives +y for +z.
    pub const ACIS_PLANE: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// An axis or a mirror plane of a `FreeCAD` feature. The rule gives +y
    /// for +z.
    pub const FREECAD_AXIS: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// The axis of an Inventor coil. The rule gives +x for +z.
    pub const INVENTOR_COIL: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// The plane of an Inventor mirror. The rule gives +y for +z.
    pub const INVENTOR_MIRROR: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// A plane that an Onshape evaluation states by its normal. The rule
    /// gives +y for +z.
    pub const ONSHAPE_EVALUATION: Self = Self::new(Seed::XUnlessNear, Square::NormalCrossSeed);
    /// The plane of an Onshape mirror. The rule gives +x for +z.
    pub const ONSHAPE_MIRROR: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// The axis of a SOLIDWORKS mate connector. The rule gives -y for +z.
    pub const SLDPRT_MATE: Self = Self::new(Seed::XUnlessNear, Square::SeedCrossNormal);
    /// An axis or a joint of a SolidCraft document. The rule gives +x for +z.
    pub const SOLIDCRAFT_AXIS: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// A Solid Edge reference plane. The rule gives +y for +z.
    pub const SOLID_EDGE_PLANE: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// The axis of a STEP CSG primitive. The rule gives +y for +z.
    pub const STEP_CSG: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// An axis in the B-rep records of a USD file. The rule gives +y for +z.
    pub const USD_BREP: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// The axis of a USD collider. The rule gives -y for +z.
    pub const USD_COLLIDER: Self = Self::new(Seed::LeastAligned, Square::SeedCrossNormal);

    const fn new(seed: Seed, square: Square) -> Self {
        Self { seed, square }
    }

    /// The x axis that this rule gives to a plane with this normal.
    ///
    /// The component of the normal along a least-aligned seed is at most
    /// `1/√3`, and along the other seed below [`NEAR_X`], so the vector that
    /// is normalized here is longer than `0.4`.
    #[must_use]
    pub fn direction(self, normal: UnitVector3) -> UnitVector3 {
        let normal = normal.0;
        let seed = match self.seed {
            Seed::LeastAligned => least_aligned(normal),
            Seed::XUnlessNear if normal.x.abs() < NEAR_X => Vector3::new(1.0, 0.0, 0.0),
            Seed::XUnlessNear => Vector3::new(0.0, 1.0, 0.0),
        };
        UnitVector3(divided_by_norm(match self.square {
            Square::Projected => projected(seed, normal),
            Square::NormalCrossSeed => normal.cross(seed),
            Square::SeedCrossNormal => seed.cross(normal),
        }))
    }
}

/// The least-aligned model axis projected into the plane of the unit vector
/// `normal`, at unit length.
pub(crate) fn shared(normal: Vector3) -> Vector3 {
    divided_by_norm(projected(least_aligned(normal), normal))
}

/// The model axis with the smallest component along `normal`.
fn least_aligned(normal: Vector3) -> Vector3 {
    if normal.x.abs() <= normal.y.abs() && normal.x.abs() <= normal.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if normal.y.abs() <= normal.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    }
}

/// `seed` less its part along the unit vector `normal`.
fn projected(seed: Vector3, normal: Vector3) -> Vector3 {
    let along = normal.x * seed.x + normal.y * seed.y + normal.z * seed.z;
    Vector3::new(
        seed.x - along * normal.x,
        seed.y - along * normal.y,
        seed.z - along * normal.z,
    )
}

fn divided_by_norm(value: Vector3) -> Vector3 {
    let norm = value.norm();
    Vector3::new(value.x / norm, value.y / norm, value.z / norm)
}

#[cfg(test)]
mod tests {
    use super::ReferenceRule;
    use crate::math::Vector3;
    use crate::units::UnitVector3;

    /// Every rule of the table with its answers for +z and +x.
    const TABLE: [(ReferenceRule, [f64; 3], [f64; 3]); 13] = [
        (
            ReferenceRule::ALIBRE_DATUM,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ),
        (ReferenceRule::ACIS_PLANE, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        (
            ReferenceRule::FREECAD_AXIS,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ),
        (
            ReferenceRule::INVENTOR_COIL,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ),
        (
            ReferenceRule::INVENTOR_MIRROR,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ),
        (
            ReferenceRule::ONSHAPE_EVALUATION,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ),
        (
            ReferenceRule::ONSHAPE_MIRROR,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ),
        (
            ReferenceRule::SLDPRT_MATE,
            [0.0, -1.0, 0.0],
            [0.0, 0.0, -1.0],
        ),
        (
            ReferenceRule::SOLIDCRAFT_AXIS,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ),
        (
            ReferenceRule::SOLID_EDGE_PLANE,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ),
        (ReferenceRule::STEP_CSG, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        (ReferenceRule::USD_BREP, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        (
            ReferenceRule::USD_COLLIDER,
            [0.0, -1.0, 0.0],
            [0.0, 0.0, -1.0],
        ),
    ];

    #[test]
    fn each_source_keeps_its_rule_for_the_model_axes() {
        for (rule, for_z, for_x) in TABLE {
            for (normal, expected) in [(UnitVector3::Z_AXIS, for_z), (UnitVector3::X_AXIS, for_x)] {
                let direction = *rule.direction(normal).as_raw();
                assert_eq!(
                    [direction.x, direction.y, direction.z],
                    expected,
                    "{rule:?}"
                );
            }
        }
    }

    #[test]
    fn every_rule_gives_a_unit_direction_in_the_plane() {
        for normal in [
            Vector3::new(1.0, 1.0, 1.0),
            Vector3::new(0.9, 0.3, -0.3),
            Vector3::new(-0.95, 0.2, 0.1),
            Vector3::new(0.1, -0.2, 0.97),
            Vector3::new(1.0e-9, 1.0, 1.0e-9),
        ] {
            let normal = UnitVector3::normalized(normal).expect("a direction");
            for (rule, _, _) in TABLE {
                let direction = rule.direction(normal);
                assert!(direction.as_raw().dot(*normal.as_raw()).abs() < 1.0e-15);
                assert!((direction.as_raw().norm() - 1.0).abs() < 1.0e-15);
            }
        }
    }

    #[test]
    fn a_rule_that_starts_at_x_starts_at_y_from_nine_tenths() {
        let near = |x: f64| {
            let normal = UnitVector3::new(Vector3::new(x, 0.0, (1.0 - x * x).sqrt()));
            ReferenceRule::ONSHAPE_MIRROR.direction(normal.expect("a unit normal"))
        };
        assert!(near(0.899).as_raw().x > 0.0);
        assert_eq!(near(0.9), UnitVector3::Y_AXIS);
        assert_eq!(near(-0.9), UnitVector3::Y_AXIS);
    }
}
