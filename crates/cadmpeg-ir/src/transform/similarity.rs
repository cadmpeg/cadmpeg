// SPDX-License-Identifier: Apache-2.0
//! How far the linear part of a transform is from a scaled rotation and from
//! a rotation, and the nearest rotation.

use super::{Transform, Transform2};
use crate::math::portable::Portable;
use crate::math::{power_of_two_bound, power_of_two_product, scale_power_of_two, Vector3};
use crate::scalar::PositiveReal;
use crate::units::{FiniteVector3, ProperRigidTransform};

pub(super) const EPS_RIGID: f64 = 1.0e-9;

struct Gram {
    squares: [f64; 3],
    products: [f64; 3],
}

impl Gram {
    fn of([x, y, z]: [Vector3; 3]) -> Self {
        let dot =
            |left: Vector3, right: Vector3| left.x * right.x + left.y * right.y + left.z * right.z;
        Self {
            squares: [dot(x, x), dot(y, y), dot(z, z)],
            products: [dot(x, y), dot(x, z), dot(y, z)],
        }
    }

    fn deviation_from(&self, square: f64) -> f64 {
        self.squares
            .iter()
            .map(|value| (value - square).abs())
            .chain(self.products.iter().map(|value| value.abs()))
            .fold(0.0, f64::max)
    }

    /// The mean of the squared lengths. Three equal squares are their mean
    /// without rounding.
    fn mean_square(&self) -> f64 {
        let [x, y, z] = self.squares;
        x + ((y - x) + (z - x)) / 3.0
    }

    fn largest_eigenvalue(&self) -> f64 {
        let mean = self.mean_square();
        let [xy, xz, yz] = self.products;
        let [x, y, z] = self.squares.map(|square| square - mean);
        let spread = (x * x + y * y + z * z + 2.0 * (xy * xy + xz * xz + yz * yz)) / 6.0;
        if spread <= 0.0 {
            return mean;
        }
        let width = spread.sqrt();
        let [x, y, z, xy, xz, yz] = [x, y, z, xy, xz, yz].map(|entry| entry / width);
        let determinant = x * (y * z - yz * yz) - xy * (xy * z - yz * xz) + xz * (xy * yz - y * xz);
        let angle = (0.5 * determinant).clamp(-1.0, 1.0).portable_acos() / 3.0;
        mean + 2.0 * width * angle.portable_cos()
    }
}

/// The uniform scale that fits a linear map best.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity {
    /// The root mean square of the lengths of the linear columns.
    pub scale: PositiveReal,
    /// The largest entry of `|LᵀL / scale² − I|`: zero for a rotation or a
    /// reflection times a scale. An error `e` in the length of a column adds
    /// about `2e` to it.
    pub deviation: f64,
    /// Whether the map reverses orientation.
    pub mirrored: bool,
}

impl Transform {
    /// The uniform scale of the linear part, where its deviation from a
    /// similarity is at most `tolerance`.
    ///
    /// A mirrored map is a similarity; [`Similarity::mirrored`] states it. A
    /// tolerance of infinity gives the best scale of every map. A zero linear
    /// part has no scale.
    #[must_use]
    pub fn similarity(self, tolerance: f64) -> Option<Similarity> {
        let (gram, exponent) = self.scaled_gram()?;
        let square = gram.mean_square();
        let deviation = gram.deviation_from(square) / square;
        if deviation > tolerance {
            return None;
        }
        Some(Similarity {
            scale: PositiveReal::new(scale_power_of_two(square.sqrt(), exponent)?.get())?,
            deviation,
            mirrored: self.orientation().is_some_and(|sign| sign < 0.0),
        })
    }

    /// The greatest factor by which the linear part stretches a length: its
    /// largest singular value, and exactly one for a rotation or a reflection
    /// within the rounding that [`Self::is_proper_rigid`] admits.
    #[must_use]
    pub fn largest_stretch(self) -> f64 {
        if self.rigid_deviation() <= EPS_RIGID {
            return 1.0;
        }
        self.scaled_gram().map_or(0.0, |(gram, exponent)| {
            power_of_two_product(gram.largest_eigenvalue().sqrt(), exponent)
        })
    }

    /// The largest entry of `|LᵀL − I|` for the linear part `L`: zero for a
    /// rotation and for a reflection.
    #[must_use]
    pub fn rigid_deviation(self) -> f64 {
        Gram::of(self.linear_columns().map(FiniteVector3::get)).deviation_from(1.0)
    }

    /// Classifies whether the linear part is rigid within `tolerance`
    /// (measured by [`Self::rigid_deviation`]), returning `Some(true)` for a
    /// reflection and `Some(false)` for a proper rigid motion.
    #[must_use]
    pub fn is_rigid_within(self, tolerance: f64) -> Option<bool> {
        if self.rigid_deviation() > tolerance {
            return None;
        }
        let [x, y, z] = self.linear_columns().map(FiniteVector3::get);
        let determinant = x.cross(y).dot(z);
        if (determinant - 1.0).abs() <= tolerance {
            Some(false)
        } else if (determinant + 1.0).abs() <= tolerance {
            Some(true)
        } else {
            None
        }
    }

    /// The right-handed rigid transform that this one states with a rounding
    /// of at most `tolerance`, measured by [`Self::rigid_deviation`].
    ///
    /// A transform that is [proper rigid](Self::is_proper_rigid) is returned
    /// as it is. Another one gets the rotation nearest to its linear part, so
    /// each later test for a rigid placement accepts it. The translation is
    /// kept. A mirrored map has no such rotation.
    #[must_use]
    pub fn nearest_rigid(self, tolerance: f64) -> Option<ProperRigidTransform> {
        /// Each step squares the deviation, so these take a deviation of one
        /// tenth to rounding.
        const STEPS: usize = 5;
        if self.rigid_deviation() > tolerance {
            return None;
        }
        if let Some(rigid) = ProperRigidTransform::new(self) {
            return Some(rigid);
        }
        let mut columns = self.linear_columns().map(FiniteVector3::get);
        for _ in 0..STEPS {
            columns = closer_to_rotation(columns);
        }
        let mut rows = self.rows;
        for (column, vector) in columns.into_iter().enumerate() {
            for (row, component) in rows.iter_mut().zip([vector.x, vector.y, vector.z]) {
                row[column] = component;
            }
        }
        ProperRigidTransform::new(Self::affine(rows)?)
    }

    /// The right-handed rigid transform and the uniform scale, applied before
    /// it, that this transform states with a rounding of at most `tolerance`,
    /// measured by [`Similarity::deviation`].
    ///
    /// A transform that is [proper rigid](Self::is_proper_rigid) is returned
    /// as it is, with the scale one. A mirrored map has neither.
    #[must_use]
    pub fn scaled_rigid(self, tolerance: f64) -> Option<(ProperRigidTransform, PositiveReal)> {
        if let Some(rigid) = ProperRigidTransform::new(self) {
            return Some((rigid, PositiveReal::ONE));
        }
        let scale = self.similarity(tolerance)?.scale;
        let mut rows = self.rows;
        for row in &mut rows {
            for value in &mut row[..3] {
                *value /= scale.get();
            }
        }
        let rigid = Self::affine(rows)?.nearest_rigid(f64::INFINITY)?;
        Some((rigid, scale))
    }

    /// The placement of a component that this transform states with a rounding
    /// of at most `tolerance`, measured by [`Similarity::deviation`].
    ///
    /// A rounded rigid placement becomes its
    /// [nearest rigid transform](Self::nearest_rigid). A placement that
    /// mirrors or scales uniformly is returned as it is. One that shears,
    /// scales unequally or has no volume is none.
    #[must_use]
    pub fn component_placement(self, tolerance: f64) -> Option<Self> {
        self.similarity(tolerance)?;
        Some(self.nearest_rigid(tolerance).map_or(self, Self::from))
    }

    fn scaled_gram(self) -> Option<(Gram, i32)> {
        let largest = self
            .rows
            .iter()
            .flat_map(|row| &row[..3])
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let exponent = power_of_two_bound(largest)?;
        let columns = self.linear_columns().map(|column| {
            let column = column.get();
            let scaled = |value| power_of_two_product(value, -exponent);
            Vector3::new(scaled(column.x), scaled(column.y), scaled(column.z))
        });
        Some((Gram::of(columns), exponent))
    }
}

fn closer_to_rotation(columns: [Vector3; 3]) -> [Vector3; 3] {
    let Gram {
        squares,
        products: [xy, xz, yz],
    } = Gram::of(columns);
    let [x, y, z] = columns;
    let corrected = |column: Vector3, products: [f64; 3]| {
        let image = x.scale(products[0]) + y.scale(products[1]) + z.scale(products[2]);
        column + (column - image).scale(0.5)
    };
    [
        corrected(x, [squares[0], xy, xz]),
        corrected(y, [xy, squares[1], yz]),
        corrected(z, [xz, yz, squares[2]]),
    ]
}

struct Gram2 {
    squares: [f64; 2],
    product: f64,
}

impl Gram2 {
    fn of([x, y]: [[f64; 2]; 2]) -> Self {
        let dot = |left: [f64; 2], right: [f64; 2]| left[0] * right[0] + left[1] * right[1];
        Self {
            squares: [dot(x, x), dot(y, y)],
            product: dot(x, y),
        }
    }

    fn deviation_from(&self, square: f64) -> f64 {
        (self.squares[0] - square)
            .abs()
            .max((self.squares[1] - square).abs())
            .max(self.product.abs())
    }

    fn mean_square(&self) -> f64 {
        let [x, y] = self.squares;
        f64::midpoint(x, y)
    }
}

impl Transform2 {
    /// The uniform scale of the linear part, where its deviation from a
    /// similarity is at most `tolerance`.
    ///
    /// A mirrored map is a similarity; [`Similarity::mirrored`] states it. A
    /// tolerance of infinity gives the best scale of every map. A zero linear
    /// part has no scale.
    #[must_use]
    pub fn similarity(self, tolerance: f64) -> Option<Similarity> {
        let (gram, exponent) = self.scaled_gram()?;
        let square = gram.mean_square();
        let deviation = gram.deviation_from(square) / square;
        if deviation > tolerance {
            return None;
        }
        Some(Similarity {
            scale: PositiveReal::new(scale_power_of_two(square.sqrt(), exponent)?.get())?,
            deviation,
            mirrored: self.orientation().is_some_and(|sign| sign < 0.0),
        })
    }

    /// The largest entry of `|LᵀL − I|` for the linear part `L`: zero for a
    /// rotation and for a reflection.
    #[must_use]
    pub fn rigid_deviation(self) -> f64 {
        let [[a, b, _], [c, d, _]] = self.rows;
        Gram2::of([[a, c], [b, d]]).deviation_from(1.0)
    }

    /// Whether this is a finite, right-handed rigid transform.
    #[must_use]
    pub fn is_proper_rigid(self) -> bool {
        let [[a, b, _], [c, d, _]] = self.rows;
        self.rigid_deviation() <= EPS_RIGID && (a * d - b * c - 1.0).abs() <= EPS_RIGID
    }

    fn scaled_gram(self) -> Option<(Gram2, i32)> {
        let [[a, b, _], [c, d, _]] = self.rows;
        let largest = [a, b, c, d]
            .into_iter()
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let exponent = power_of_two_bound(largest)?;
        let scaled = |value| power_of_two_product(value, -exponent);
        Some((
            Gram2::of([[scaled(a), scaled(c)], [scaled(b), scaled(d)]]),
            exponent,
        ))
    }
}

#[cfg(test)]
mod tests;
