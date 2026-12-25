// SPDX-License-Identifier: Apache-2.0
//! Body operation wire-form tests.

mod operations;
mod patterns;
mod unit_variants;

use crate::design::ops::shared::tests::generated::face_selection as selection;
use crate::design::selection::{OrderedSelection, SetSelection};

fn faces(key: u32) -> SetSelection {
    selection(key)
}

fn ordered(key: u32) -> OrderedSelection {
    selection(key)
}
