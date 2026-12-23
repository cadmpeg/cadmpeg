// SPDX-License-Identifier: Apache-2.0
//! Every pattern, template, body operation, and shared type of §6.5, written,
//! read back strictly, and written again; the stated wire forms; and the
//! schema of each type.

mod joints;
mod operations;
mod patterns;
mod unit_variants;

use crate::design::ops::shared::tests::fixtures::lit as literal;
use crate::design::ops::shared::tests::generated::face_selection as selection;
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::selection::{OrderedSelection, SetSelection};

fn faces(key: u32) -> SetSelection {
    selection(key)
}

fn ordered(key: u32) -> OrderedSelection {
    selection(key)
}

fn options() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("nx:single_output"),
        NativeOption::Bool(literal(true)),
    )])
}

fn settings() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("sldprt:flex_accuracy"),
        NativeOption::Integer(literal(3)),
    )])
}
