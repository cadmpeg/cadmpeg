// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 compressed B-rep (`156`) and compressed single-wire (`155`)
//! bitstream readers producing [`crate::model::geomz`] values.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod brep;
mod curves;
pub(crate) mod nurbs;

pub(crate) use brep::{read_brep_data_compress, read_single_wire_body_compress, GeomzHost};

#[cfg(test)]
mod tests;
