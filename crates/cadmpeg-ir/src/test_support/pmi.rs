// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `pmi` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::design::names::NativeName;
use crate::pmi::{PmiQuantity, PmiValue};

pub fn named(text: &str) -> NativeName {
    NativeName::text(
        crate::codec_id!("test"),
        cadmpeg_core::text::NonBlankString::new(text).expect("a name"),
    )
}

pub fn length(value: f64) -> PmiValue {
    PmiValue::new(value, PmiQuantity::Length).expect("finite length")
}
