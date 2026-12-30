// SPDX-License-Identifier: Apache-2.0
//! Every unit variant of an enum of `body.rs`, and of the shared enums these
//! operations use, tagged by `kind` has one spelling: `{"kind": name}`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::design::ops::body::{Heal, PatternMethod, SplitMethod};
use crate::design::tests::unit_variants::{assert_units_refuse_value, reads, Reader};

/// §2.5: a unit variant of an adjacently tagged enum of `body.rs` is its
/// `kind` alone and refuses a stated `value`.
#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let readers: [(&'static str, Reader); 3] = [
        ("Heal", reads::<Heal>),
        ("PatternMethod", reads::<PatternMethod>),
        ("SplitMethod", reads::<SplitMethod>),
    ];
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ops/body.rs");
    assert_units_refuse_value(&[file], &BTreeMap::from(readers));
}
