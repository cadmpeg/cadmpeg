// SPDX-License-Identifier: Apache-2.0
//! Readers of the parameter-design scope records of each feature family that
//! the design states.

use cadmpeg_f3d_native::ids::native_stream;

macro_rules! or_none {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

pub(super) mod axis_bindings;
pub(crate) mod delete_face;
pub(crate) mod extrude;
pub(crate) mod form_cages;
pub(crate) mod hole;
pub(crate) mod linked_items;
pub(crate) mod move_owners;
pub(crate) mod paste_copy;
pub(crate) mod pattern_seeds;
pub(crate) mod reverse_normal;
pub(crate) mod revolve;
pub(crate) mod scope_order;
pub(crate) mod sweep_loft;
#[cfg(test)]
mod tests;
mod thread_companions;
pub(crate) mod unstitch;

fn unique_feature_match<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}
