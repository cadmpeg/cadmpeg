// SPDX-License-Identifier: Apache-2.0
//! Wire-form checks for surfacing, wireframe, form, and mesh types.

use std::collections::BTreeMap;
use std::path::Path;

use super::*;
use crate::design::tests::unit_variants::{assert_units_refuse_value, reads, Reader};

/// §2.5: each value has one spelling, so a unit variant of an adjacently
/// tagged enum is its `kind` alone and refuses a stated `value`.
#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let readers: [(&'static str, Reader); 4] = [
        ("ExtendLimit", reads::<ExtendLimit>),
        ("ExtendMethod", reads::<ExtendMethod>),
        ("MeshConversion", reads::<MeshConversion>),
        ("MeshKind", reads::<MeshKind>),
    ];
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ops/surface.rs");
    assert_units_refuse_value(&[file], &BTreeMap::from(readers));
}
