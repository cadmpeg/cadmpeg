// SPDX-License-Identifier: Apache-2.0
//! Whether one closed shell of triangles lies inside another.

use std::borrow::Cow;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::shell_volume::{turn_about, ShellVolume};

use crate::mesh_index::corner_reach;

pub(crate) type Triangle = [[f64; 3]; 3];

const INSIDE_TURN: f64 = 0.5;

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

    /// Whether the box of this shell holds the box of the smaller `inner`. The
    /// two boxes come from display coordinates, so a face that both shells
    /// touch can lie outside by the rounding of these coordinates.
    fn can_enclose(&self, inner: &ClosedShell<'_>) -> bool {
        let [low, high] = inner.bounds.map(Point3::from);
        let reach = corner_reach(low).max(corner_reach(high));
        self.volume.abs() > inner.volume.abs()
            && (0..3).all(|axis| {
                self.bounds[0][axis] <= inner.bounds[0][axis] + reach
                    && self.bounds[1][axis] >= inner.bounds[1][axis] - reach
            })
    }

    fn holds(&self, point: Point3) -> bool {
        let turns = self
            .triangles()
            .map(|triangle| turn_about(triangle.map(Point3::from), point))
            .sum::<f64>();
        turns.abs() > INSIDE_TURN
    }

    /// Those of `shells` that enclose this one, the smallest first, whichever
    /// way the shells face. Of two shells on the same surface, neither encloses
    /// the other. The test of a shell against its triangles runs when the
    /// caller asks for the next one.
    pub(crate) fn shells_around<'s, T: 's>(
        &self,
        shells: impl Iterator<Item = (&'s ClosedShell<'s>, T)>,
    ) -> impl Iterator<Item = T> + 's {
        let mut around = shells
            .filter(|(shell, _)| shell.can_enclose(self))
            .collect::<Vec<_>>();
        around.sort_by(|(left, _), (right, _)| left.volume.abs().total_cmp(&right.volume.abs()));
        let point = around.first().and_then(|_| self.point());
        around
            .into_iter()
            .filter(move |(shell, _)| point.is_some_and(|point| shell.holds(point)))
            .map(|(_, place)| place)
    }

    fn triangles(&self) -> impl Iterator<Item = &Triangle> {
        self.faces.iter().flat_map(|face| face.iter())
    }

    /// The middle of the largest triangle.
    fn point(&self) -> Option<Point3> {
        self.triangles()
            .map(|triangle| {
                let [a, b, c] = triangle.map(Point3::from);
                let area = b.vector_from(a).cross(c.vector_from(a)).norm();
                (area, triangle)
            })
            .max_by(|left, right| left.0.total_cmp(&right.0))
            .map(|(_, [a, b, c])| {
                let [x, y, z] = [0, 1, 2].map(|axis| (a[axis] + b[axis] + c[axis]) / 3.0);
                Point3::new(x, y, z)
            })
    }
}
