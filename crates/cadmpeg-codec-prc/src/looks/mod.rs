// SPDX-License-Identifier: Apache-2.0
//! Colors, styles, materials, textures, pictures and line patterns of a PRC
//! model, mapped to CADIR appearances, assets and appearance bindings.
//!
//! The product tree decides which style each entity inherits. This module
//! turns those style references into appearances and binds them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod apply;
mod bind;
mod pictures;
mod resolve;
mod textures;

#[cfg(test)]
mod tests;

pub(crate) use apply::{apply, ExactBody};
pub(crate) use bind::StreamSource;
