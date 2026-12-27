// SPDX-License-Identifier: Apache-2.0
//! Whether one closed shell of triangles lies inside another.

use std::borrow::Cow;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::shell_volume::{
    largest_triangle_center, point_containment, ShellContainment, ShellVolume,
};

pub(crate) type Triangle = [[f64; 3]; 3];

/// A closed shell that encloses space, as the triangles of its faces.
#[derive(Debug)]
pub(crate) struct ClosedShell<'a> {
    faces: Vec<Cow<'a, [Triangle]>>,
    volume: f64,
    bounds: [[f64; 3]; 2],
}

impl<'a> ClosedShell<'a> {
    /// `None` where the triangles enclose nothing.
    pub(crate) fn new(faces: Vec<Cow<'a, [Triangle]>>) -> Option<Self> {
        let mut volume = ShellVolume::default();
        let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for triangle in faces.iter().flat_map(|face| face.iter()) {
            volume.add_face(&[triangle.map(Point3::from)], None)?;
            for corner in triangle {
                for axis in 0..3 {
                    bounds[0][axis] = bounds[0][axis].min(corner[axis]);
                    bounds[1][axis] = bounds[1][axis].max(corner[axis]);
                }
            }
        }
        Some(Self {
            faces,
            volume: volume.signed()?,
            bounds,
        })
    }

    /// The enclosed volume, positive where the triangles face outward.
    pub(crate) fn volume(&self) -> f64 {
        self.volume
    }

    /// Whether `inner` lies inside this shell, whichever way the two face. Of two
    /// shells on the same surface, neither lies inside the other.
    fn encloses(&self, inner: &ClosedShell<'_>) -> bool {
        let boxed = (0..3).all(|axis| {
            self.bounds[0][axis] <= inner.bounds[0][axis]
                && self.bounds[1][axis] >= inner.bounds[1][axis]
        });
        self.volume.abs() > inner.volume.abs()
            && boxed
            && inner.point().is_some_and(|point| {
                matches!(
                    point_containment(
                        self.triangles().map(|triangle| triangle.map(Point3::from)),
                        point
                    ),
                    ShellContainment::Inside
                )
            })
    }

    /// Those of `shells` that enclose this one, the smallest first.
    pub(crate) fn shells_around<'s, T>(
        &self,
        shells: impl Iterator<Item = (&'s ClosedShell<'s>, T)>,
    ) -> Vec<T> {
        let mut around = shells
            .filter(|(shell, _)| shell.encloses(self))
            .collect::<Vec<_>>();
        around.sort_by(|(left, _), (right, _)| left.volume.abs().total_cmp(&right.volume.abs()));
        around.into_iter().map(|(_, place)| place).collect()
    }

    fn triangles(&self) -> impl Iterator<Item = &Triangle> {
        self.faces.iter().flat_map(|face| face.iter())
    }

    /// The middle of the largest triangle.
    fn point(&self) -> Option<Point3> {
        largest_triangle_center(self.triangles().map(|triangle| triangle.map(Point3::from)))
    }
}
