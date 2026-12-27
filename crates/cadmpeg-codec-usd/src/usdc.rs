// SPDX-License-Identifier: Apache-2.0
//! The USDC binary layer reader (spec §9).
//!
//! The reader decodes the structural sections and the field values of a
//! layer into the parsed form of a text layer.

mod compression;
mod integers;
mod layer;
mod sections;
mod value;
pub(crate) mod write;

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::text::syntax::Layer;

pub(crate) fn read<'a>(
    ctx: &DecodeContext<'a>,
    file: View<'a>,
) -> Result<(Layer, BTreeSet<&'static str>), CodecError> {
    let structure = sections::read(ctx, file)?;
    layer::build(ctx, &structure)
}

/// The path of `element`, a prim, variant, target, or property name, under
/// `parent` (spec §9.5).
fn join_path(parent: &str, element: &str, property: bool) -> String {
    if property {
        format!("{parent}.{element}")
    } else if parent == "/" {
        format!("/{element}")
    } else if element.starts_with(['{', '[']) || parent.ends_with('}') {
        format!("{parent}{element}")
    } else {
        format!("{parent}/{element}")
    }
}
