// SPDX-License-Identifier: Apache-2.0
//! Solvers and planar tests over checked numbers.

/// Adaptive span halving of a sampled curve polyline.
#[doc(hidden)]
pub mod halve;
/// The least value of a function of one parameter.
#[doc(hidden)]
pub mod minimum;
/// Scaled planar intersections and exact orientation signs.
#[doc(hidden)]
pub mod planar;
/// The plane through a set of points.
#[doc(hidden)]
pub mod point_plane;
/// Real roots of univariate polynomials.
#[doc(hidden)]
pub mod polynomial;
/// Scaled least-squares solvers.
#[doc(hidden)]
pub mod solve;
