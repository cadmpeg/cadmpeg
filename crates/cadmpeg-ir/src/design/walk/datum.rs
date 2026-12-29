// SPDX-License-Identifier: Apache-2.0
//! The walk over datums (§6.2).

use crate::design::ops::datum::{Datum, DatumElement};

walk_fields! {
    struct Datum { element, link, native_options, source_settings }
    enum DatumElement {
        Points(f0),
        Axis(f0),
        Plane(f0),
        Frame(f0),
    }
}
