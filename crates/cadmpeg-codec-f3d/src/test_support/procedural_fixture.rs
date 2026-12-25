// SPDX-License-Identifier: Apache-2.0
//! Procedural-surface payload helpers for synthetic SMBH tests.

use crate::test_support::smbh_blocks_fixture::generated_curve_block;
use crate::test_support::tokens_fixture::{t_dbl, t_ident, t_long};

pub(crate) fn push_optional_value_quartet(surface: &mut Vec<u8>) {
    for value in [1.0, 0.0, 1.0, 0.0] {
        surface.push(0x0a);
        t_dbl(surface, value);
    }
}

pub(crate) fn push_revision_cl_scale(surface: &mut Vec<u8>, with_path: bool) {
    // One member: type, curve, endpoints, support, pcurve, flags, subdata.
    t_long(surface, 1);
    t_long(surface, 1);
    surface.extend_from_slice(&generated_curve_block());
    surface.push(0x0a);
    t_dbl(surface, 0.0);
    surface.push(0x0a);
    t_dbl(surface, 1.0);
    t_ident(surface, "null_surface");
    t_ident(surface, "nullbs");
    surface.push(0x0b);
    t_long(surface, -1);
    // Subdata type 213 with one row and one column: leading pair plus
    // `column_count + 1` trailing pairs in the revision encoding.
    t_long(surface, 213);
    t_long(surface, 1);
    t_long(surface, 1);
    for value in [0.0, 1.0, -0.5, 0.25, 0.75, 0.75] {
        t_dbl(surface, value);
    }
    surface.push(0x0b);
    if with_path {
        surface.extend_from_slice(&generated_curve_block());
        surface.push(0x0a);
        t_dbl(surface, 0.0);
        surface.push(0x0a);
        t_dbl(surface, 1.0);
    } else {
        t_ident(surface, "null_curve");
    }
    t_long(surface, 0);
    t_long(surface, -1);
}
