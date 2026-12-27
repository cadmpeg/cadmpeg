// SPDX-License-Identifier: Apache-2.0
//! Triangle meshes that the mesh file codecs share.
//!
//! A codec reads its file into a [`ReadFile`], which [`decode`] turns into a
//! tessellation of the root definition of a document. [`encode`] places every
//! body through the occurrences of a document, tessellates its exact faces, and
//! joins the face meshes at their shared edges. [`faceted`] states the meshes
//! of a document as plane faces.

pub mod brep;
mod collect;
mod decode;
mod encode;
mod facet;
mod history;
mod loss;
mod mesh;
mod read;
mod write;

pub use decode::{decode, inspect, Namespaces};
pub use encode::encode;
pub use facet::{faceted, FacetOptions, Faceted};
pub use loss::MeshLossCode;
pub use mesh::{unit_normal, Mesh};
pub use read::{malformed, number, point, probe, stated_name, ReadFile, MAX_NESTING};
pub use write::{count, one_line, single};

#[cfg(test)]
mod test_support;
