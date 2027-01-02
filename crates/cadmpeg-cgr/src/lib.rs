// SPDX-License-Identifier: Apache-2.0
//! The CATIA graphical representation: the stream directory, the scene tree,
//! the tessellated spans and their projection into CADIR.

pub mod directory;
pub mod lower;
pub mod mesh;
pub mod points;
pub mod scene;
pub mod tree;
pub mod trim;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
