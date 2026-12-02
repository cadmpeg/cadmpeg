// SPDX-License-Identifier: Apache-2.0
//! Project parameter-design features and dispatch per feature family.

use crate::ids::native_stream;

pub(super) mod axis_bindings;
pub(crate) mod form_cages;

pub(crate) mod move_owners;
pub(crate) mod paste_copy;
pub(crate) mod pattern_seeds;
pub(crate) mod reverse_normal;
mod thread_companions;
pub(crate) mod unstitch;

macro_rules! or_none {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

pub(crate) mod delete_face;
pub(crate) mod extrude;

fn unique_feature_match<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(crate) mod hole;
pub(crate) mod revolve;
pub(crate) mod scope_order;
pub(crate) mod sweep_loft;
#[cfg(test)]
mod tests;
