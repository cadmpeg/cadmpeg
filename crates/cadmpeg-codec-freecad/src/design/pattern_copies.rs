// SPDX-License-Identifier: Apache-2.0
//! The surfaces that the stored shape of a pattern adds, as a test of the axis
//! that its copies turn about, run along, or mirror in.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use super::axis_line::{COINCIDENT_DISTANCE, PARALLEL_SINE};
use super::{placed, DesignReferenceGraph};

/// The most comparisons of surfaces for one axis. An axis past it is assumed.
// resource-cap: MAX_COMPARISONS = 4
const MAX_COMPARISONS: usize = 4_000_000;

/// An unbounded plane or cylinder, without a side.
#[derive(Clone, Copy)]
struct Carrier {
    origin: Point3,
    axis: UnitVector3,
    /// `None` is a plane, with `axis` as its normal.
    radius: Option<f64>,
}

impl Carrier {
    /// `None` for another kind of surface.
    fn new(surface: &Surface, placement: Transform) -> Option<Self> {
        let shown = placed::surface(surface)?;
        let (origin, axis, radius) = match shown.as_ref() {
            SolvedSurfaceGeometry::Plane(plane) => (plane.origin(), *plane.frame().axis(), None),
            SolvedSurfaceGeometry::Cylinder(cylinder) => (
                cylinder.origin(),
                *cylinder.frame().axis(),
                Some(cylinder.radius().get()),
            ),
            _ => return None,
        };
        Self {
            origin: origin.get(),
            axis,
            radius,
        }
        .moved(placement)
    }

    /// The carrier under a rigid motion or a reflection.
    fn moved(self, motion: Transform) -> Option<Self> {
        Some(Self {
            origin: motion.apply_point(self.origin)?.get(),
            axis: UnitVector3::normalized(motion.apply_vector(*self.axis.as_raw())?.get())?,
            radius: self.radius,
        })
    }

    fn coincides(self, other: Self) -> bool {
        let axis = *self.axis.as_raw();
        if axis.cross(*other.axis.as_raw()).norm() > PARALLEL_SINE {
            return false;
        }
        let between = other.origin.vector_from(self.origin);
        match (self.radius, other.radius) {
            (None, None) => axis.dot(between).abs() <= COINCIDENT_DISTANCE,
            (Some(radius), Some(other)) => {
                (radius - other).abs() <= COINCIDENT_DISTANCE
                    && axis.cross(between).norm() <= COINCIDENT_DISTANCE
            }
            _ => false,
        }
    }
}

/// The surfaces a pattern repeats, and those its shape adds.
pub(super) struct Copies {
    repeated: Vec<Carrier>,
    added: Vec<Carrier>,
}

impl Copies {
    /// Reads the stored shapes of the pattern `owner`, of `base`, the feature
    /// it changes, and of the features `seeds` it repeats. `None` where they
    /// add no plane or cylinder that shows a copy.
    pub(super) fn read(
        references: DesignReferenceGraph<'_>,
        owner: &str,
        base: &str,
        seeds: &[&str],
    ) -> Option<Self> {
        let before = carriers(references, base, "Shape")?;
        let mut repeated = Vec::new();
        for seed in seeds {
            repeated.extend(carriers(references, seed, "Shape")?);
            repeated.extend(carriers(references, seed, "AddSubShape").unwrap_or_default());
            let entered = references
                .properties_by_owner
                .get(seed)
                .and_then(|owned| super::property(owned, "BaseFeature"))
                .and_then(super::scalar_link)
                .and_then(crate::native::LinkTarget::object)
                .filter(|object| !object.is_empty());
            if let Some(entered) = entered {
                repeated.extend(carriers(references, entered, "Shape")?);
            }
        }
        let after = carriers(references, owner, "Shape")?;
        if after.len().checked_mul(before.len())? > MAX_COMPARISONS {
            return None;
        }
        let added = after
            .into_iter()
            .filter(|carrier| !before.iter().any(|held| held.coincides(*carrier)))
            .collect::<Vec<_>>();
        (!added.is_empty()).then_some(Self { repeated, added })
    }

    /// Whether `count` copies under each of `lines` are few enough to compare.
    pub(super) fn admits(&self, count: usize, lines: usize) -> bool {
        [self.added.len(), count, lines]
            .into_iter()
            .try_fold(self.repeated.len(), usize::checked_mul)
            .is_some_and(|comparisons| comparisons <= MAX_COMPARISONS)
    }

    /// Whether each added surface is a repeated surface under one of `motions`.
    pub(super) fn explained_by(&self, motions: &[Transform]) -> bool {
        self.added.iter().all(|added| {
            motions.iter().any(|motion| {
                self.repeated.iter().any(|repeated| {
                    repeated
                        .moved(*motion)
                        .is_some_and(|moved| moved.coincides(*added))
                })
            })
        })
    }
}

fn carriers(
    references: DesignReferenceGraph<'_>,
    object: &str,
    name: &str,
) -> Option<Vec<Carrier>> {
    let owned = references.properties_by_owner.get(object)?;
    let property = super::property(owned, name)?;
    let (surfaces, placement) = references.shapes.surfaces(&property.id)?;
    Some(
        surfaces
            .into_iter()
            .filter_map(|surface| Carrier::new(surface, placement))
            .collect(),
    )
}

/// The turn by `angle` radians about the line at `origin`.
pub(super) fn turn(origin: Point3, axis: UnitVector3, angle: f64) -> Option<Transform> {
    let axis = *axis.as_raw();
    let (sine, cosine) = angle.sin_cos();
    fixing(origin, |vector| {
        let along = axis.scale(axis.dot(vector) * (1.0 - cosine));
        let across = axis.cross(vector).scale(sine);
        let kept = vector.scale(cosine);
        Vector3::new(
            kept.x + across.x + along.x,
            kept.y + across.y + along.y,
            kept.z + across.z + along.z,
        )
    })
}

/// The reflection in the plane at `origin`.
pub(super) fn reflection(origin: Point3, normal: UnitVector3) -> Option<Transform> {
    let normal = *normal.as_raw();
    fixing(origin, |vector| {
        let twice = normal.scale(-2.0 * normal.dot(vector));
        Vector3::new(vector.x + twice.x, vector.y + twice.y, vector.z + twice.z)
    })
}

/// The translation by `distance` along `direction`.
pub(super) fn translation(direction: UnitVector3, distance: f64) -> Option<Transform> {
    let step = direction.as_raw().scale(distance);
    Transform::affine([
        [1.0, 0.0, 0.0, step.x],
        [0.0, 1.0, 0.0, step.y],
        [0.0, 0.0, 1.0, step.z],
    ])
}

/// The affine map with the linear part `linear` that keeps `origin`.
fn fixing(origin: Point3, linear: impl Fn(Vector3) -> Vector3) -> Option<Transform> {
    let [x, y, z] = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ]
    .map(&linear);
    let image = linear(origin.vector_from(Point3::new(0.0, 0.0, 0.0)));
    Transform::affine([
        [x.x, y.x, z.x, origin.x - image.x],
        [x.y, y.y, z.y, origin.y - image.y],
        [x.z, y.z, z.z, origin.z - image.z],
    ])
}
