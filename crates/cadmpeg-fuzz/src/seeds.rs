// SPDX-License-Identifier: Apache-2.0
//! Seed builders shared by the seed-generator binaries, one module per format.

pub mod catia;
pub mod creo;
#[cfg(feature = "f3d")]
pub mod f3d;
pub mod nx;
pub mod sldprt;
pub mod solidedge;
