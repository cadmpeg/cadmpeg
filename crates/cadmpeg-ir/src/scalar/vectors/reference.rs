// SPDX-License-Identifier: Apache-2.0
//! The x axis of a plane, an axis or a joint whose source states none.
//!
//! A neutral carrier whose source states no x axis takes
//! [`UnitVector3::derived_reference`]. The constants of [`ReferenceRule`] are
//! the sources that have a rule of their own.

use super::UnitVector3;
use crate::math::Vector3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seed {
    LeastAligned,
    XUnlessNear,
    XUnlessAboveNear,
    YUnlessNear,
    ZUnlessNearX,
    ZBelowNearX,
    ZUnlessNearY,
    CyclicAfterLargest,
    FirstAwayFromNormal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Square {
    Projected,
    NormalCrossSeed,
    SeedCrossNormal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleKind {
    Seeded { seed: Seed, square: Square },
    AlongXFallback,
    StepAxis,
}

const NEAR_X: f64 = 0.9;
const ALONG_X: f64 = 1.0e-6;
const STEP_AXIS_PARALLEL: f64 = 1.0e-12;
/// Above `1/√3`, so one of three axes always lies below it.
const AWAY_FROM_NORMAL: f64 = 0.6;

/// The rule by which a source derives the x axis of a plane, an axis or a
/// joint for which it states none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferenceRule {
    kind: RuleKind,
}

impl ReferenceRule {
    /// A datum plane or axis of an Alibre part. The rule gives +x for +z.
    pub const ALIBRE_DATUM: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// A plane surface of an ACIS save that states no `u` vector. The rule
    /// gives +y for +z.
    pub const ACIS_PLANE: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// A plane of a Creo outline that holds one model coordinate. The rule
    /// gives +x for +z.
    pub const CREO_OUTLINE_PLANE: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// A solved pattern plane of a Fusion document. The rule gives +x for +z.
    pub const F3D_SOLVED_PLANE: Self = Self::new(Seed::CyclicAfterLargest, Square::Projected);
    /// An axis or a mirror plane of a `FreeCAD` feature. The rule gives +y
    /// for +z.
    pub const FREECAD_AXIS: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// The axis of an Inventor coil. The rule gives +x for +z.
    pub const INVENTOR_COIL: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// A plane that an Onshape evaluation states by its normal. The rule
    /// gives +y for +z.
    pub const ONSHAPE_EVALUATION: Self = Self::new(Seed::XUnlessNear, Square::NormalCrossSeed);
    /// The zero-angle direction of an Onshape cylindrical-face helix. The rule
    /// gives -y for +z.
    pub const ONSHAPE_HELIX: Self = Self::new(Seed::LeastAligned, Square::SeedCrossNormal);
    /// A principal plane of a `Shapr3D` document. The rule gives +x for +z.
    pub const SHAPR3D_PRINCIPAL_PLANE: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// The axis of a SOLIDWORKS mate connector. The rule gives -y for +z.
    pub const SLDPRT_MATE: Self = Self::new(Seed::XUnlessNear, Square::SeedCrossNormal);
    /// An axis or a joint of a `SolidCraft` document. The rule gives +x for +z.
    pub const SOLIDCRAFT_AXIS: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// The unturned radial reference of a `SolidCraft` coil. The rule projects
    /// +x unless the axis lies along ±x within `1e-6`, where it uses `axis × +y`.
    pub const SOLIDCRAFT_COIL: Self = Self {
        kind: RuleKind::AlongXFallback,
    };
    /// The axes in which a `SolidCraft` document stores the anchor of a face
    /// plane. The rule projects the first of x, y and z whose component along
    /// the normal is below 0.6. It gives +x for +z.
    pub const SOLIDCRAFT_FACE_ANCHOR: Self =
        Self::new(Seed::FirstAwayFromNormal, Square::Projected);
    /// A Solid Edge reference plane, or a plane that an assembly relation
    /// picks. The rule gives +y for +z.
    pub const SOLID_EDGE_PLANE: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// The axis of a STEP CSG primitive. The rule gives +y for +z.
    pub const STEP_CSG: Self = Self::new(Seed::LeastAligned, Square::NormalCrossSeed);
    /// The default reference axis of a STEP XML (STPX) axis placement:
    /// projects +x unless `|axis.x| >= 0.9`, else +y.
    pub const STEP_STPX: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// The reference direction of an NX datum plane without an explicit x axis:
    /// projects +x unless `|axis.x| >= 0.9`, else +y.
    pub const NX_DATUM: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// The fallback x axis of a Parasolid record normalization: `axis × +x`
    /// unless `|axis.x| >= 0.9`, else `axis × +y`.
    pub const PARASOLID_AXIS: Self = Self::new(Seed::XUnlessNear, Square::NormalCrossSeed);
    /// The fallback in-plane axis of a SOLIDWORKS tessellation owner index:
    /// `axis × +x` unless `|axis.x| >= 0.9`, else `axis × +y`.
    pub const SLDPRT_OWNER_INDEX: Self = Self::new(Seed::XUnlessNear, Square::NormalCrossSeed);
    /// The fallback plane axis of a Vectorworks profile B-rep: `normal × +x`
    /// unless `|normal.x| >= 0.9`, else `normal × +y`.
    pub const VWX_PLANE: Self = Self::new(Seed::XUnlessNear, Square::NormalCrossSeed);
    /// The frame y axis of a `SketchUp` note derived from an x hint:
    /// `x × +z` unless `|x.z| > 0.9`, else `x × +y`.
    pub const SKP_X_HINT: Self = Self::new(Seed::ZUnlessNearY, Square::NormalCrossSeed);
    /// The frame x axis of a `SketchUp` note derived from a z hint:
    /// `+z × z` unless `|z.z| > 0.9`, else `+x × z`.
    pub const SKP_Z_HINT: Self = Self::new(Seed::ZUnlessNearX, Square::SeedCrossNormal);
    /// The fallback x axis of an IFC plane frame: projects +x unless
    /// `|z.x| >= 0.9`, else +y.
    pub const IFC_PLANE: Self = Self::new(Seed::XUnlessNear, Square::Projected);
    /// The fallback section x axis of a Revit family sweep: `+x × tangent`
    /// unless `|tangent.x| >= 0.9`, else `+y × tangent`.
    pub const RVT_SWEEP_SECTION: Self = Self::new(Seed::XUnlessNear, Square::SeedCrossNormal);
    /// A `FreeCAD` axis-line frame test helper: `+z × normal` unless
    /// `|normal.z| >= 0.9`, else `+x × normal`.
    pub const FREECAD_TEST_AXIS: Self = Self::new(Seed::ZBelowNearX, Square::SeedCrossNormal);
    /// A Solid Edge draft-plane test helper: projects +y unless
    /// `|normal.y| >= 0.9`, else +x.
    pub const SOLID_EDGE_TEST_PLANE: Self = Self::new(Seed::YUnlessNear, Square::Projected);
    /// A Parasolid circle-carrier test helper: projects +x unless
    /// `|axis.x| > 0.9`, else +y.
    pub const PARASOLID_TEST_AXIS: Self = Self::new(Seed::XUnlessAboveNear, Square::Projected);
    /// The default reference axis of a STEP placement (ISO 10303-42
    /// `first_proj_axis`): projects +x unless `|axis.x| >= 1 - 1e-12`, else +y.
    pub const STEP_AXIS: Self = Self {
        kind: RuleKind::StepAxis,
    };

    const fn new(seed: Seed, square: Square) -> Self {
        Self {
            kind: RuleKind::Seeded { seed, square },
        }
    }

    /// The x axis that this rule gives to a plane with this normal.
    ///
    /// The component of the normal along a least-aligned seed is at most
    /// `1/√3`, and along the other seeds below [`NEAR_X`] or `1/√2` (or
    /// `1 - 1e-6` for [`Self::SOLIDCRAFT_COIL`]), so the vector that is
    /// normalized here is nonzero and finite.
    #[must_use]
    pub fn direction(self, normal: UnitVector3) -> UnitVector3 {
        let perpendicular = match self.kind {
            RuleKind::Seeded { seed, square } => {
                let seed = match seed {
                    Seed::LeastAligned => least_aligned(normal.0),
                    Seed::XUnlessNear if normal.0.x.abs() < NEAR_X => Vector3::new(1.0, 0.0, 0.0),
                    Seed::XUnlessNear => Vector3::new(0.0, 1.0, 0.0),
                    Seed::XUnlessAboveNear if normal.0.x.abs() > NEAR_X => {
                        Vector3::new(0.0, 1.0, 0.0)
                    }
                    Seed::XUnlessAboveNear => Vector3::new(1.0, 0.0, 0.0),
                    Seed::YUnlessNear if normal.0.y.abs() < NEAR_X => Vector3::new(0.0, 1.0, 0.0),
                    Seed::YUnlessNear => Vector3::new(1.0, 0.0, 0.0),
                    Seed::ZUnlessNearY if normal.0.z.abs() > NEAR_X => Vector3::new(0.0, 1.0, 0.0),
                    Seed::ZUnlessNearY => Vector3::new(0.0, 0.0, 1.0),
                    Seed::ZBelowNearX if normal.0.z.abs() < NEAR_X => Vector3::new(0.0, 0.0, 1.0),
                    Seed::ZBelowNearX => Vector3::new(1.0, 0.0, 0.0),
                    Seed::ZUnlessNearX if normal.0.z.abs() > NEAR_X => Vector3::new(1.0, 0.0, 0.0),
                    Seed::ZUnlessNearX => Vector3::new(0.0, 0.0, 1.0),
                    Seed::CyclicAfterLargest => {
                        let [x, y, z] = [normal.0.x.abs(), normal.0.y.abs(), normal.0.z.abs()];
                        if x >= y && x >= z {
                            Vector3::new(0.0, 1.0, 0.0)
                        } else if y >= z {
                            Vector3::new(0.0, 0.0, 1.0)
                        } else {
                            Vector3::new(1.0, 0.0, 0.0)
                        }
                    }
                    Seed::FirstAwayFromNormal => {
                        if normal.0.x.abs() < AWAY_FROM_NORMAL {
                            Vector3::new(1.0, 0.0, 0.0)
                        } else if normal.0.y.abs() < AWAY_FROM_NORMAL {
                            Vector3::new(0.0, 1.0, 0.0)
                        } else {
                            Vector3::new(0.0, 0.0, 1.0)
                        }
                    }
                };
                match square {
                    Square::Projected => normal.perpendicular_part(seed),
                    Square::NormalCrossSeed => normal.0.cross(seed),
                    Square::SeedCrossNormal => seed.cross(normal.0),
                }
            }
            RuleKind::AlongXFallback => {
                let toward_x = normal.perpendicular_part(Vector3::new(1.0, 0.0, 0.0));
                if toward_x.norm() > ALONG_X {
                    toward_x
                } else {
                    normal.0.cross(Vector3::new(0.0, 1.0, 0.0))
                }
            }
            RuleKind::StepAxis => {
                let seed = if normal.0.x.abs() >= 1.0 - STEP_AXIS_PARALLEL {
                    Vector3::new(0.0, 1.0, 0.0)
                } else {
                    Vector3::new(1.0, 0.0, 0.0)
                };
                normal.perpendicular_part(seed)
            }
        };
        UnitVector3(divided_by_norm(perpendicular))
    }
}

pub(crate) fn shared(normal: Vector3) -> Vector3 {
    divided_by_norm(UnitVector3(normal).perpendicular_part(least_aligned(normal)))
}

fn least_aligned(normal: Vector3) -> Vector3 {
    if normal.x.abs() <= normal.y.abs() && normal.x.abs() <= normal.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if normal.y.abs() <= normal.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    }
}

fn divided_by_norm(value: Vector3) -> Vector3 {
    let norm = value.norm();
    Vector3::new(value.x / norm, value.y / norm, value.z / norm)
}

/// Derive a stable in-plane reference direction from an axis.
///
/// The least-aligned global basis axis is projected onto the plane normal to
/// `axis`, then normalized. Degenerate axes fall back to global x.
pub fn derive_reference_direction(axis: Vector3) -> Vector3 {
    let norm = axis.norm();
    let axis = if norm.is_finite() && norm != 0.0 {
        Vector3::new(axis.x / norm, axis.y / norm, axis.z / norm)
    } else if let Some(unit) =
        crate::scalar::FiniteVector3::new(axis).and_then(crate::scalar::FiniteVector3::unit_nonzero)
    {
        unit
    } else {
        return Vector3::new(1.0, 0.0, 0.0);
    };
    crate::scalar::reference::shared(axis)
}

#[cfg(test)]
mod tests {
    use super::ReferenceRule;
    use crate::math::Vector3;
    use crate::scalar::UnitVector3;

    const TABLE: [(ReferenceRule, [[f64; 3]; 3]); 15] = [
        (
            ReferenceRule::ALIBRE_DATUM,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::ACIS_PLANE,
            [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [-0.8, 0.0, 0.6]],
        ),
        (
            ReferenceRule::CREO_OUTLINE_PLANE,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::F3D_SOLVED_PLANE,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::FREECAD_AXIS,
            [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [-0.8, 0.0, 0.6]],
        ),
        (
            ReferenceRule::INVENTOR_COIL,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::ONSHAPE_EVALUATION,
            [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
        ),
        (
            ReferenceRule::ONSHAPE_HELIX,
            [[0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::SHAPR3D_PRINCIPAL_PLANE,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::SLDPRT_MATE,
            [[0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]],
        ),
        (
            ReferenceRule::SOLIDCRAFT_AXIS,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::SOLIDCRAFT_COIL,
            [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.8, 0.0, -0.6]],
        ),
        (
            ReferenceRule::SOLIDCRAFT_FACE_ANCHOR,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        ),
        (
            ReferenceRule::SOLID_EDGE_PLANE,
            [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [-0.8, 0.0, 0.6]],
        ),
        (
            ReferenceRule::STEP_CSG,
            [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [-0.8, 0.0, 0.6]],
        ),
    ];

    #[test]
    fn each_source_keeps_its_rule() {
        let normals = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.6, 0.0, 0.8]];
        for (rule, answers) in TABLE {
            for (normal, expected) in normals.into_iter().zip(answers) {
                let normal = UnitVector3::new(normal.into()).expect("a unit normal");
                let direction = *rule.direction(normal).as_raw();
                assert!(
                    (direction - Vector3::from(expected)).norm() < 1.0e-15,
                    "{rule:?} gives {direction:?} for {normal:?}"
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
            for (rule, _) in TABLE {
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
            ReferenceRule::ALIBRE_DATUM.direction(normal.expect("a unit normal"))
        };
        assert!(near(0.899).as_raw().x > 0.0);
        assert_eq!(near(0.9), UnitVector3::Y_AXIS);
        assert_eq!(near(-0.9), UnitVector3::Y_AXIS);
    }

    #[test]
    fn a_plane_across_a_world_axis_takes_x_or_else_y_exactly() {
        let bits = |vector: Vector3| [vector.x, vector.y, vector.z].map(f64::to_bits);
        for rule in [
            ReferenceRule::CREO_OUTLINE_PLANE,
            ReferenceRule::SHAPR3D_PRINCIPAL_PLANE,
        ] {
            for sign in [1.0, -1.0] {
                for (normal, expected) in [
                    ([sign, 0.0, 0.0], [0.0, 1.0, 0.0]),
                    ([0.0, sign, 0.0], [1.0, 0.0, 0.0]),
                    ([0.0, 0.0, sign], [1.0, 0.0, 0.0]),
                ] {
                    let normal = UnitVector3::new(normal.into()).expect("a unit normal");
                    assert_eq!(
                        bits(*rule.direction(normal).as_raw()),
                        bits(expected.into()),
                        "{rule:?} at {normal:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_face_anchor_starts_at_the_first_axis_below_six_tenths() {
        for (normal, seed) in [
            ([0.59, 0.0, (1.0 - 0.59_f64 * 0.59).sqrt()], [1.0, 0.0, 0.0]),
            ([-0.6, 0.0, 0.8], [0.0, 1.0, 0.0]),
            ([0.6, 0.8, 0.0], [0.0, 0.0, 1.0]),
            ([0.7, -0.7, 0.02_f64.sqrt()], [0.0, 0.0, 1.0]),
        ] {
            let normal = UnitVector3::new(normal.into()).expect("a unit normal");
            let expected = normal.perpendicular_part(seed.into());
            let expected = expected.scale(1.0 / expected.norm());
            let direction = *ReferenceRule::SOLIDCRAFT_FACE_ANCHOR
                .direction(normal)
                .as_raw();
            assert!((direction - expected).norm() < 1.0e-15, "{normal:?}");
        }
    }

    #[test]
    fn skp_hint_rules_switch_strictly_above_nine_tenths() {
        let with_z = |z: f64| UnitVector3::new(Vector3::new((1.0 - z * z).sqrt(), 0.0, z)).unwrap();
        let exact = with_z(0.9);
        let above = with_z(0.901);
        assert_eq!(
            ReferenceRule::SKP_X_HINT.direction(exact),
            UnitVector3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap()
        );
        assert!(ReferenceRule::SKP_X_HINT.direction(above).as_raw().z > 0.0);
        assert!(ReferenceRule::SKP_Z_HINT.direction(exact).as_raw().y > 0.0);
        assert_eq!(
            ReferenceRule::SKP_Z_HINT.direction(above),
            UnitVector3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap()
        );
    }

    #[test]
    fn derived_basis_and_rule_basis_are_right_handed_orthonormal() {
        for raw in [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(1.0, 1.0e-12, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 2.0, -3.0),
        ] {
            let axis = UnitVector3::normalized(raw).expect("unit axis");
            let [u, v] = axis.derived_basis();
            assert!((u.as_raw().norm() - 1.0).abs() < 1.0e-15);
            assert!((v.as_raw().norm() - 1.0).abs() < 1.0e-15);
            assert!(u.as_raw().dot(*axis.as_raw()).abs() < 1.0e-15);
            assert!(v.as_raw().dot(*axis.as_raw()).abs() < 1.0e-15);
            assert!(u.as_raw().dot(*v.as_raw()).abs() < 1.0e-15);
            assert!((u.as_raw().cross(*v.as_raw()) - *axis.as_raw()).norm() < 1.0e-15);
        }
    }
}
