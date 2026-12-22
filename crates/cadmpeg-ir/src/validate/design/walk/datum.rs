// SPDX-License-Identifier: Apache-2.0
//! The walk over datums (§6.2).

use cadmpeg_core::CodecError;

use crate::design::ops::datum::{Datum, DatumElement};

use super::{Collect, Walk};

collect_fields! {
    struct Datum { element, link, native_options, source_settings }
    enum DatumElement {
        Points(f0),
        Axis(f0),
        Plane(f0),
        Frame(f0),
    }
}
