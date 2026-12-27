// SPDX-License-Identifier: Apache-2.0
//! Shared parser, framer, B-rep decoder, and writer primitives for Autodesk
//! `ShapeManager` (ASM) and Spatial ACIS model streams.
//!
//! - [`asm_header`], [`acis_header`], and [`kernel_header`] parse binary
//!   headers and locate solved and history partitions.
//! - [`sab`] and [`sat`] frame binary SAB and text SAT/SMT streams into a
//!   shared token model.
//! - [`dialect`] owns `acis:` kernel dialect rows and verified save-format
//!   bands (majors 217 and 218).
//! - [`brep`], [`nurbs`], [`history`], and [`edit`] decode neutral B-rep
//!   geometry, cached/procedural splines, and history, and patch records.
//! - [`ids`] carries the format namespace for emitted entity IDs.

pub mod acis_header;
mod analytic;
pub mod asm_header;
mod binary_stream;
pub mod brep;
pub mod dialect;
pub mod edit;
mod fast_hash;
pub mod history;
pub mod ids;
pub mod kernel_header;
/// Byte-offset constants generated from `docs/layouts/asm.toml`.
mod layout;
pub mod nurbs;
pub mod sab;
pub mod sat;

pub mod stream_error;
pub mod units;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
