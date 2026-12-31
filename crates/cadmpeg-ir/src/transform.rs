// SPDX-License-Identifier: Apache-2.0
//! Finite affine transforms.

use crate::scalar::checked_feature_geometry;
use crate::scalar::{FiniteVector, OrthonormalFrame3};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::math::{Point2, Point3, Vector3};
use crate::scalar::sum::{finite_dot, ExactSignedSum, ScaledValue};
use crate::scalar::UnitVector3;
use crate::scalar::{FinitePoint3, FiniteVector3};
use crate::scalar::{FiniteReal, PositiveReal};

/// A row-major affine transform applied to two-dimensional geometry.
///
/// The two stored rows preserve the source coefficients. The bottom row
/// `[0, 0, 1]` is a fact of the type: it is produced by [`Self::rows`] and is
/// neither carried nor compared.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct Transform2 {
    rows: [[f64; 3]; 2],
}

const BOTTOM_ROW_2: [f64; 3] = [0.0, 0.0, 1.0];
const BOTTOM_ROW_4: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

impl<'de> Deserialize<'de> for Transform2 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_validated(
            deserializer,
            Self::affine,
            "transform2 coefficients must be finite",
        )
    }
}

impl<'de> Deserialize<'de> for Transform {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_validated(
            deserializer,
            Self::affine,
            "transform coefficients must be finite",
        )
    }
}

impl Default for Transform2 {
    fn default() -> Self {
        Self::identity()
    }
}

impl Transform2 {
    /// The identity transform.
    pub fn identity() -> Self {
        Self {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        }
    }

    /// Build an affine transform from the two linear rows and translation.
    #[must_use]
    pub fn affine(rows: [[f64; 3]; 2]) -> Option<Self> {
        FiniteReal::admit(rows).map(Self::from_finite_rows)
    }

    /// Build an affine transform from finite coefficients. Every coefficient
    /// is finite, so the rows keep the admission of [`Self::affine`] without
    /// a check.
    pub fn from_finite_rows(rows: [[FiniteReal; 3]; 2]) -> Self {
        Self {
            rows: rows.map(|row| row.map(FiniteReal::get)),
        }
    }

    /// The affine rows, without the constant bottom row.
    #[must_use]
    pub fn affine_rows(self) -> [[f64; 3]; 2] {
        self.rows
    }

    /// Row-major 3×3 matrix, with the constant bottom row.
    #[must_use]
    pub fn rows(self) -> [[f64; 3]; 3] {
        [self.rows[0], self.rows[1], BOTTOM_ROW_2]
    }

    /// Applies this affine transform to a two-dimensional point.
    pub fn apply_point(self, point: Point2) -> Point2 {
        apply_2d(self.rows, [point.u, point.v, 1.0])
    }

    /// Applies this transform's linear component to a two-dimensional vector.
    pub fn apply_vector(self, vector: Point2) -> Point2 {
        apply_2d(self.rows.map(|[a, b, _]| [a, b]), [vector.u, vector.v])
    }

    /// Composes two-dimensional transforms as `self * right` for column-vector
    /// application.
    pub fn compose(self, right: Self) -> Result<Self, TransformError> {
        compose_affine(self.rows, right.rows()).map(Self::from_finite_rows)
    }

    /// Sign of the linear determinant; absent for a singular map.
    /// Products retain their exponent range until cancellation is complete.
    pub fn orientation(self) -> Option<f64> {
        let [[a, b, _], [c, d, _]] = self.rows;
        let mut determinant = ExactSignedSum::default();
        determinant.add_product(a, d);
        determinant.add_product(-b, c);
        let value = determinant.finish()?;
        Some(value.rescale(value.exponent())?.get().signum())
    }
}

fn apply_2d<const N: usize>(rows: [[f64; N]; 2], components: [f64; N]) -> Point2 {
    let [u, v] =
        rows.map(|row| finite_dot(row, components).map_or_else(|plain| plain, FiniteReal::get));
    Point2::new(u, v)
}

fn compose_affine<const R: usize, const C: usize>(
    left: [[f64; C]; R],
    right: [[f64; C]; C],
) -> Result<[[FiniteReal; C]; R], TransformError> {
    let mut rows = [[FiniteReal::ZERO; C]; R];
    for (row, values) in rows.iter_mut().enumerate() {
        for (column, value) in values.iter_mut().enumerate() {
            *value = finite_dot(left[row], std::array::from_fn(|inner| right[inner][column]))
                .map_err(|_| TransformError::NonFinite)?;
        }
    }
    Ok(rows)
}

fn add_cofactor_product(
    sum: &mut ExactSignedSum,
    matrix: &[[f64; 3]; 3],
    row: usize,
    column: usize,
    factor: f64,
) {
    let r1 = (row + 1) % 3;
    let r2 = (row + 2) % 3;
    let c1 = (column + 1) % 3;
    let c2 = (column + 2) % 3;
    sum.add_factors([matrix[r1][c1], matrix[r2][c2], factor]);
    sum.add_factors([-matrix[r1][c2], matrix[r2][c1], factor]);
}

/// Exact-product determinant of a finite 3×3 linear component.
fn linear_determinant(matrix: &[[f64; 3]; 3]) -> Option<ScaledValue> {
    let [a, b, c] = matrix;
    let mut determinant = ExactSignedSum::default();
    for factors in [
        [a[0], b[1], c[2]],
        [a[1], b[2], c[0]],
        [a[2], b[0], c[1]],
        [-a[0], b[2], c[1]],
        [-a[1], b[0], c[2]],
        [-a[2], b[1], c[0]],
    ] {
        determinant.add_factors(factors);
    }
    determinant.finish()
}

/// Failure to compute a finite affine transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransformError {
    /// Arithmetic produced a non-finite coefficient.
    #[error("transform arithmetic produced non-finite coefficients")]
    NonFinite,
    /// The linear component has no inverse.
    #[error("transform linear component is singular")]
    Singular,
}

/// A row-major affine transform applied to a body's geometry.
///
/// The three stored rows preserve the source coefficients. The bottom row
/// `[0, 0, 0, 1]` is a fact of the type: it is produced by [`Self::rows`] and
/// is neither carried nor compared.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct Transform {
    #[serde(serialize_with = "serialize_rows")]
    #[cfg_attr(feature = "schema", schemars(with = "[[f64; 4]; 3]"))]
    rows: [FiniteVector<4>; 3],
}

fn serialize_rows<S: serde::Serializer>(
    rows: &[FiniteVector<4>; 3],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    rows.map(FiniteVector::get).serialize(serializer)
}

impl Default for Transform {
    fn default() -> Self {
        Self::identity()
    }
}

impl Transform {
    /// The identity transform.
    pub fn identity() -> Self {
        let (one, zero) = (FiniteReal::ONE, FiniteReal::ZERO);
        Self::from_finite_rows([
            [one, zero, zero, zero],
            [zero, one, zero, zero],
            [zero, zero, one, zero],
        ])
    }

    /// Build an affine transform from the three linear rows and translation.
    #[must_use]
    pub fn affine(rows: [[f64; 4]; 3]) -> Option<Self> {
        FiniteReal::admit(rows).map(Self::from_finite_rows)
    }

    /// The reflection in the plane through `origin` with the unit normal
    /// `normal`.
    #[must_use]
    pub fn reflection(origin: Point3, normal: Vector3) -> Option<Self> {
        let offset = 2.0 * (origin.x * normal.x + origin.y * normal.y + origin.z * normal.z);
        let n: [f64; 3] = normal.into();
        let mut rows = [[0.0; 4]; 3];
        for (row, values) in rows.iter_mut().enumerate() {
            for (column, value) in values.iter_mut().take(3).enumerate() {
                let identity = if row == column { 1.0 } else { 0.0 };
                *value = identity - 2.0 * n[row] * n[column];
            }
            values[3] = offset * n[row] + 0.0;
        }
        Self::affine(rows)
    }

    /// The linear map that sends the x, y and z axes to `columns`.
    #[must_use]
    pub fn from_columns([x, y, z]: [Vector3; 3]) -> Option<Self> {
        Self::affine([
            [x.x, y.x, z.x, 0.0],
            [x.y, y.y, z.y, 0.0],
            [x.z, y.z, z.z, 0.0],
        ])
    }

    /// Build an affine transform from finite coefficients. Every coefficient
    /// is finite, so the rows keep the admission of [`Self::affine`] without
    /// a check.
    pub fn from_finite_rows(rows: [[FiniteReal; 4]; 3]) -> Self {
        Self {
            rows: rows.map(FiniteVector::from),
        }
    }

    /// Replace the translation and keep the linear rows. The linear rows are
    /// held finite and every translation component is finite, so the result
    /// keeps the admission of [`Self::affine`] without a check.
    #[must_use]
    pub fn with_translation(self, translation: FiniteVector3) -> Self {
        let mut rows = self.rows;
        for (row, component) in rows.iter_mut().zip(translation.components()) {
            *row = row.with_fourth(component);
        }
        Self { rows }
    }

    /// Multiply only the translation by a positive length-unit scale.
    /// The admitted linear rows are kept. A translation overflow is refused.
    #[must_use]
    pub fn scaled_translation(self, scale: PositiveReal) -> Option<Self> {
        let [x, y, z] = self.affine_rows().map(|row| row[3] * scale.get());
        let translation = FiniteVector3::new(Vector3::new(x, y, z))?;
        Some(self.with_translation(translation))
    }

    /// The affine rows, without the constant bottom row.
    #[must_use]
    pub fn affine_rows(self) -> [[f64; 4]; 3] {
        self.rows.map(FiniteVector::get)
    }

    /// Row-major 4×4 matrix, with the constant bottom row.
    #[must_use]
    pub fn rows(self) -> [[f64; 4]; 4] {
        let [x, y, z] = self.affine_rows();
        [x, y, z, BOTTOM_ROW_4]
    }

    /// The transform of a row-major 4×4 matrix, the inverse of [`Self::rows`].
    /// It is absent where a coefficient is not finite or the bottom row is not
    /// `[0, 0, 0, 1]`.
    #[must_use]
    pub fn from_matrix([x, y, z, bottom]: [[f64; 4]; 4]) -> Option<Self> {
        if bottom != BOTTOM_ROW_4 {
            return None;
        }
        Self::affine([x, y, z])
    }

    /// Whether this is a finite, right-handed rigid transform.
    pub fn is_proper_rigid(&self) -> bool {
        self.rigid_mirrored(similarity::EPS_RIGID) == Some(false)
    }

    /// Whether `self` agrees with `other`: their translations lie within
    /// `translation` of each other, and each pair of columns of their linear
    /// parts, the images of the axes, within `axes` times the length of the
    /// longer column.
    #[must_use]
    pub fn agrees_with(self, other: Self, translation: f64, axes: f64) -> bool {
        let apart = |left: FiniteVector3, right: FiniteVector3| (left.get() - right.get()).norm();
        apart(self.translation(), other.translation()) <= translation
            && self
                .linear_columns()
                .into_iter()
                .zip(other.linear_columns())
                .all(|(left, right)| {
                    apart(left, right) <= axes * left.get().norm().max(right.get().norm())
                })
    }

    /// Composes transforms as `self * right` for column-vector application.
    pub fn compose(self, right: Self) -> Result<Self, TransformError> {
        compose_affine(self.affine_rows(), right.rows()).map(Self::from_finite_rows)
    }

    /// Applies this affine transform to a point.
    ///
    /// Finite coefficients and a finite operand still overflow: a translation
    /// near the finite range added to a coordinate near it sums to an infinity.
    /// The result is absent when any coordinate is not finite.
    #[must_use]
    pub fn apply_point(self, point: Point3) -> Option<FinitePoint3> {
        self.apply_point_reaching(point).ok()
    }

    pub(crate) fn apply_point_reaching(self, point: Point3) -> Result<FinitePoint3, Point3> {
        let components = [point.x, point.y, point.z, 1.0];
        match self.affine_rows().map(|row| finite_dot(row, components)) {
            [Ok(x), Ok(y), Ok(z)] => Ok(FinitePoint3::from_coordinates(x, y, z)),
            coordinates => {
                let [x, y, z] = coordinates
                    .map(|coordinate| coordinate.map_or_else(|plain| plain, FiniteReal::get));
                Err(Point3::new(x, y, z))
            }
        }
    }

    /// Applies this transform's linear component to a vector.
    ///
    /// The result is absent when any component is not finite, which finite
    /// coefficients and a finite operand still produce by overflow.
    #[must_use]
    pub fn apply_vector(self, vector: Vector3) -> Option<FiniteVector3> {
        let components = [vector.x, vector.y, vector.z];
        let linear = self.affine_rows().map(|row| [row[0], row[1], row[2]]);
        Some(FiniteVector3::from_components(
            finite_dot(linear[0], components).ok()?,
            finite_dot(linear[1], components).ok()?,
            finite_dot(linear[2], components).ok()?,
        ))
    }

    /// Sign of the linear determinant; absent for a singular map.
    /// Products retain their exponent range until cancellation is complete.
    pub fn orientation(self) -> Option<f64> {
        let matrix = self.affine_rows().map(|row| [row[0], row[1], row[2]]);
        let value = linear_determinant(&matrix)?;
        Some(value.rescale(value.exponent())?.get().signum())
    }

    /// Applies the inverse-transpose linear transform and normalizes the result.
    pub fn apply_normal(self, normal: Vector3) -> Option<UnitVector3> {
        if !normal.is_finite() {
            return None;
        }
        self.apply_finite_normal(normal)
    }

    /// Applies the inverse-transpose linear transform to an admitted unit
    /// normal and normalizes the result.
    pub fn apply_unit_normal(self, normal: UnitVector3) -> Option<UnitVector3> {
        self.apply_finite_normal(*normal.as_raw())
    }

    fn apply_finite_normal(self, normal: Vector3) -> Option<UnitVector3> {
        let matrix = self.affine_rows().map(|row| [row[0], row[1], row[2]]);
        let determinant = linear_determinant(&matrix)?;
        let orientation = determinant.rescale(determinant.exponent())?.get().signum();
        let components = [normal.x, normal.y, normal.z];
        let values: [Option<ScaledValue>; 3] = std::array::from_fn(|row| {
            let mut sum = ExactSignedSum::default();
            for (column, component) in components.into_iter().enumerate() {
                add_cofactor_product(&mut sum, &matrix, row, column, component);
            }
            sum.finish()
        });
        UnitVector3::from_exact_sums(values, orientation < 0.0)
    }

    /// Inverts a finite affine transform with a nonsingular linear component.
    pub fn try_inverse_affine(self) -> Result<Self, TransformError> {
        let m = self.affine_rows();
        let inverse_linear = self.inverse_linear()?;
        let translation = [m[0][3], m[1][3], m[2][3]];
        let mut rows = [[FiniteReal::ZERO; 4]; 3];
        for row in 0..3 {
            rows[row][..3].copy_from_slice(&inverse_linear[row]);
            rows[row][3] = finite_dot(inverse_linear[row].map(FiniteReal::get), translation)
                .map_err(|_| TransformError::NonFinite)?
                .negated();
        }
        Ok(Self::from_finite_rows(rows))
    }

    fn inverse_linear(self) -> Result<[[FiniteReal; 3]; 3], TransformError> {
        let matrix = self.affine_rows().map(|row| [row[0], row[1], row[2]]);
        let determinant = linear_determinant(&matrix).ok_or(TransformError::Singular)?;
        let mut inverse = [[FiniteReal::ZERO; 3]; 3];
        for (row, entries) in inverse.iter_mut().enumerate() {
            for (column, entry) in entries.iter_mut().enumerate() {
                let mut cofactor = ExactSignedSum::default();
                add_cofactor_product(&mut cofactor, &matrix, column, row, 1.0);
                *entry = cofactor.finish().map_or(Ok(FiniteReal::ZERO), |value| {
                    value
                        .quotient(determinant)
                        .map_err(|_| TransformError::NonFinite)
                })?;
            }
        }
        Ok(inverse)
    }
}

impl Transform {
    /// Project a proper rigid transform's +Z and +X columns as a frame.
    ///
    /// A proper rigid transform bounds each column's squared-length error and
    /// pairwise dot product by `1e-9`. Its length error is below the unit
    /// tolerance, and the selected columns meet the frame tolerance.
    pub fn proper_rigid_frame(self) -> Option<OrthonormalFrame3> {
        if !self.is_proper_rigid() {
            return None;
        }
        let [x, _, z] = self.linear_columns();
        OrthonormalFrame3::new(z.get(), x.get())
    }
}

impl Transform {
    /// The translation column.
    #[must_use]
    pub fn translation(self) -> FiniteVector3 {
        let [x, y, z] = self.rows.map(|row| row.finite_components()[3]);
        FiniteVector3::from_components(x, y, z)
    }

    /// The columns of the linear part.
    #[must_use]
    pub fn linear_columns(self) -> [FiniteVector3; 3] {
        let [first, second, third] = self.rows.map(FiniteVector::finite_components);
        std::array::from_fn(|column| {
            FiniteVector3::from_components(first[column], second[column], third[column])
        })
    }

    /// If this transform is a similarity (mutually orthogonal columns of equal
    /// positive length), returns `(uniform_scale, positive_determinant)`.
    #[must_use]
    pub fn similarity_scale(self) -> Option<(f64, bool)> {
        const SIMILARITY_TOLERANCE: f64 = 1.0e-9;
        let [c0, c1, c2] = self.linear_columns().map(FiniteVector3::get);
        let n0 = c0.dot(c0);
        let n1 = c1.dot(c1);
        let n2 = c2.dot(c2);
        if !(n0.is_finite() && n1.is_finite() && n2.is_finite() && n0 > 0.0) {
            return None;
        }
        let tol = SIMILARITY_TOLERANCE * n0;
        let ok = (n1 - n0).abs() <= tol
            && (n2 - n0).abs() <= tol
            && c0.dot(c1).abs() <= tol
            && c0.dot(c2).abs() <= tol
            && c1.dot(c2).abs() <= tol;
        if !ok {
            return None;
        }
        let det = c0.cross(c1).dot(c2);
        Some((n0.sqrt(), det >= 0.0))
    }
}

checked_feature_geometry!(
    /// A finite right-handed rigid feature placement.
    ProperRigidTransform, Transform, value, value.is_proper_rigid(),
    "ProperRigidTransform must be a finite right-handed rigid transform"
);

impl ProperRigidTransform {
    /// Return the identity placement.
    pub fn identity() -> Self {
        Self(Transform::identity())
    }

    /// Replace the translation and keep the linear rows. Rigidity is a
    /// condition on the linear rows alone, so the result keeps the admission
    /// without a check.
    #[must_use]
    pub fn with_translation(self, translation: FiniteVector3) -> Self {
        Self(self.0.with_translation(translation))
    }

    /// Scale the translation while keeping the admitted rigid linear rows.
    #[must_use]
    pub fn scaled_translation(self, scale: PositiveReal) -> Option<Self> {
        Some(Self(self.0.scaled_translation(scale)?))
    }
}

mod similarity;
mod turn;

pub use similarity::Similarity;
pub use turn::Turn;

#[cfg(test)]
mod tests {
    use super::{PositiveReal, Transform, Transform2, TransformError};
    use crate::math::{Point3, Vector3};
    use crate::scalar::{FinitePoint3, FiniteVector3};
    use cadmpeg_core::serde_erase::json;

    mod admission;
    mod numeric;

    #[test]
    fn composition_and_inverse_preserve_points_and_vectors() {
        let transform = Transform::affine([
            [2.0, 0.5, 0.0, 4.0],
            [0.0, 3.0, 0.0, -2.0],
            [0.0, 0.0, 4.0, 1.0],
        ])
        .expect("affine transform");
        let point = Point3::new(1.0, 2.0, 3.0);
        let vector = Vector3::new(1.0, 2.0, 3.0);
        let inverse = transform
            .try_inverse_affine()
            .expect("invertible affine transform");
        assert_eq!(
            transform
                .apply_point(point)
                .and_then(|placed| inverse.apply_point(placed.get()))
                .map(FinitePoint3::get),
            Some(point)
        );
        assert_eq!(Transform::identity().compose(transform), Ok(transform));
        assert_eq!(
            transform.apply_vector(vector).map(FiniteVector3::get),
            Some(Vector3::new(3.0, 6.0, 12.0))
        );
    }

    #[test]
    fn finite_transform_application_rejects_overflow() {
        let transform = Transform::affine([
            [1.0, 0.0, 0.0, f64::MAX],
            [0.0, 1e200, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("affine transform");
        assert_eq!(transform.apply_point(Point3::new(f64::MAX, 0.0, 0.0)), None);
        assert_eq!(transform.apply_vector(Vector3::new(0.0, 1e200, 0.0)), None);
        assert_eq!(
            transform
                .apply_point(Point3::new(0.0, 0.0, 1.0))
                .map(FinitePoint3::get),
            Some(Point3::new(f64::MAX, 0.0, 1.0))
        );
    }

    #[test]
    fn finite_transform_composition_rejects_overflow() {
        let transform = Transform::affine([
            [1e200, 0.0, 0.0, 0.0],
            [0.0, 1e200, 0.0, 0.0],
            [0.0, 0.0, 1e200, 0.0],
        ])
        .unwrap();
        assert_eq!(transform.compose(transform), Err(TransformError::NonFinite));
        assert!(Transform::affine(transform.affine_rows()).is_some());
    }

    #[test]
    fn finite_transform_inverse_rejects_overflow() {
        let transform = Transform::affine([
            [0.5, 0.0, 0.0, f64::MAX],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        assert_eq!(
            transform.try_inverse_affine(),
            Err(TransformError::NonFinite)
        );
        assert!(Transform::affine(transform.affine_rows()).is_some());
    }

    #[test]
    fn normal_uses_inverse_transpose_and_rejects_singular_transforms() {
        let transform = Transform::affine([
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("affine transform");
        assert_eq!(
            transform
                .apply_normal(Vector3::new(1.0, 1.0, 0.0))
                .map(Vector3::from),
            Some(Vector3::new(
                1.0 / 5.0_f64.sqrt(),
                2.0 / 5.0_f64.sqrt(),
                0.0
            ))
        );
        assert_eq!(
            transform
                .apply_unit_normal(crate::scalar::UnitVector3::X_AXIS)
                .map(Vector3::from),
            transform
                .apply_normal(Vector3::new(1.0, 0.0, 0.0))
                .map(Vector3::from)
        );
        let mut rows = transform.affine_rows();
        rows[0][0] = 0.0;
        let singular = Transform::affine(rows).expect("affine transform");
        assert_eq!(singular.try_inverse_affine(), Err(TransformError::Singular));
        assert!(singular.apply_normal(Vector3::new(1.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn a_unit_normal_maps_to_an_admitted_unit_normal() {
        use crate::scalar::UnitVector3;
        let transform = Transform::affine([
            [1.0e-300, 0.0, 0.0, 0.0],
            [0.0, 1.0e300, 0.0, 0.0],
            [0.3, 0.2, 7.0, 0.0],
        ])
        .expect("affine transform");
        for normal in [
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
            UnitVector3::Z_AXIS,
            UnitVector3::new(Vector3::new(0.6, 0.8, 0.0)).expect("unit normal"),
        ] {
            let mapped = transform
                .apply_unit_normal(normal)
                .expect("nonsingular linear component");
            assert_eq!(UnitVector3::new(*mapped.as_raw()), Some(mapped));
            assert_eq!(
                transform.apply_normal(*normal.as_raw()).map(Vector3::from),
                Some(*mapped.as_raw())
            );
        }
    }

    #[test]
    fn deserialization_admits_rows_through_the_affine_constructor() {
        use serde::de::value::Error;
        use serde::de::IntoDeserializer;
        use serde::Deserialize;

        fn from_rows<T: for<'de> Deserialize<'de>>(rows: Vec<Vec<f64>>) -> Result<T, Error> {
            T::deserialize(rows.into_deserializer())
        }
        let rows = |value: f64| {
            vec![
                vec![1.0, 0.0, 0.0, value],
                vec![0.0, 1.0, 0.0, 0.0],
                vec![0.0, 0.0, 1.0, 0.0],
            ]
        };
        assert_eq!(
            from_rows::<Transform>(rows(2.0)).ok(),
            Transform::affine([
                [1.0, 0.0, 0.0, 2.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
        );
        for value in [f64::NAN, f64::INFINITY] {
            let error = from_rows::<Transform>(rows(value)).expect_err("non-finite coefficient");
            assert_eq!(error.to_string(), "transform coefficients must be finite");
        }

        let rows2 = |value: f64| vec![vec![1.0, 0.0, value], vec![0.0, 1.0, 0.0]];
        assert_eq!(
            from_rows::<Transform2>(rows2(2.0)).ok(),
            Transform2::affine([[1.0, 0.0, 2.0], [0.0, 1.0, 0.0]])
        );
        for value in [f64::NAN, f64::NEG_INFINITY] {
            let error = from_rows::<Transform2>(rows2(value)).expect_err("non-finite coefficient");
            assert_eq!(error.to_string(), "transform2 coefficients must be finite");
        }
    }

    #[test]
    fn a_transform_carries_only_its_affine_rows() {
        assert!(Transform::affine(Transform::identity().affine_rows()).is_some());
        let mut nonfinite = Transform::identity().affine_rows();
        nonfinite[0][0] = f64::NAN;
        assert!(Transform::affine(nonfinite).is_none());

        assert!(serde_json::from_str::<Transform>(
            "[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]"
        )
        .is_err());
        let transform = serde_json::from_str::<Transform>(
            "[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]]",
        )
        .expect("three affine rows");
        assert_eq!(transform, Transform::identity());
        assert_eq!(transform.rows()[3], [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(
            json::to_string(&transform).expect("serializes"),
            "[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]]"
        );

        assert!(
            serde_json::from_str::<Transform2>("[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]]")
                .is_err()
        );
        let mut nonfinite2 = Transform2::identity().affine_rows();
        nonfinite2[1][2] = f64::INFINITY;
        assert!(Transform2::affine(nonfinite2).is_none());
        let transform2 = serde_json::from_str::<Transform2>("[[1.0,0.0,0.0],[0.0,1.0,0.0]]")
            .expect("two affine rows");
        assert_eq!(transform2, Transform2::identity());
        assert_eq!(transform2.rows()[2], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn scaling_translation_keeps_admitted_linear_rows() {
        let transform = Transform::affine([
            [0.0, -1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, -2.0],
            [0.0, 0.0, 1.0, 3.0],
        ])
        .expect("finite rows");
        let scale = PositiveReal::new(25.4).expect("positive scale");
        let scaled = transform.scaled_translation(scale).expect("finite product");
        assert_eq!(scaled.affine_rows()[0], [0.0, -1.0, 0.0, 25.4]);
        assert_eq!(scaled.affine_rows()[1], [1.0, 0.0, 0.0, -50.8]);
        assert_eq!(scaled.affine_rows()[2], [0.0, 0.0, 1.0, 3.0 * 25.4]);

        let overflow = Transform::affine([
            [1.0, 0.0, 0.0, f64::MAX],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("finite rows");
        assert_eq!(overflow.scaled_translation(scale), None);
    }

    #[test]
    fn planar_transform_composition_and_orientation_check_singularity() {
        use crate::math::Point2;

        let translate = Transform2::affine([[1.0, 0.0, 3.0], [0.0, 1.0, -4.0]]).unwrap();
        let shear = Transform2::affine([[2.0, 0.5, 0.0], [0.0, 3.0, 0.0]]).unwrap();
        let composed = translate.compose(shear).expect("finite composition");
        assert_eq!(
            composed.apply_point(Point2::new(1.0, 2.0)),
            Point2::new(6.0, 2.0)
        );
        assert_eq!(Transform2::identity().compose(shear), Ok(shear));
        assert_eq!(shear.orientation(), Some(1.0));

        let reflected = Transform2::affine([[1.0, 0.0, 0.0], [0.0, -2.0, 5.0]]).unwrap();
        assert_eq!(reflected.orientation(), Some(-1.0));

        let singular = Transform2::affine([[1.0, 2.0, 3.0], [2.0, 4.0, 5.0]]).unwrap();
        assert_eq!(singular.orientation(), None);

        let near_cancel = Transform2::affine([[1e200, 1e200, 0.0], [1e200, 1e200, 0.0]]).unwrap();
        assert_eq!(near_cancel.orientation(), None);

        let tiny = Transform2::affine([[1e-200, 0.0, 0.0], [0.0, 1e-200, 0.0]]).unwrap();
        assert_eq!(tiny.orientation(), Some(1.0));

        let overflow = Transform2::affine([[1e200, 0.0, 0.0], [0.0, 1e200, 0.0]]).unwrap();
        assert_eq!(overflow.compose(overflow), Err(TransformError::NonFinite));
    }

    #[test]
    fn a_reflection_fixes_its_plane_and_reverses_the_normal() {
        let origin = Point3::new(2.0, 0.0, 0.0);
        let normal = Vector3::new(1.0, 0.0, 0.0);
        let mirror = Transform::reflection(origin, normal).unwrap();
        let point = Point3::new(5.0, 3.0, 1.0);
        let image = point.reflected(origin, normal);
        assert_eq!(image, Point3::new(-1.0, 3.0, 1.0));
        assert_eq!(mirror.apply_point(point).unwrap().get(), image);
        assert_eq!(normal.reflected(normal), Vector3::new(-1.0, 0.0, 0.0));
    }
}

mod identity_rewrite;
