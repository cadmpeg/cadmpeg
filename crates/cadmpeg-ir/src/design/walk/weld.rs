// SPDX-License-Identifier: Apache-2.0
//! The walk over the weld records.

use crate::design::weld::{Weld, WeldOperand};

walk_fields! {
    struct Weld, scoped { id: _, scope: _, name: _, number: _, position: _, suppressed: _, operands, arrow_side: _, other_side: _, preparation: _, run: _, passes: _, symbol: _, procedure: _, bodies, native_options, source_settings, native_ref: _ }
    struct WeldOperand { role: _, selection, points: _ }
}
