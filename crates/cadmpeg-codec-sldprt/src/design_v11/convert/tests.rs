// SPDX-License-Identifier: Apache-2.0
//! Tests for the `convert` module.

use cadmpeg_ir::design::ids::FeatureId;

use super::{notes, Converted};
use crate::loss::SldprtLossCode;

#[test]
fn native_and_typed_conversions_each_charge_one_note() {
    let feature = |key: &str| FeatureId::mint(format!("sldprt:model:feature#{key}")).unwrap();
    assert!(notes(&Converted::default()).is_empty());
    let converted = Converted {
        bound: Vec::new(),
        unprojected: vec![(feature("1"), "a bend states its own radius")],
        unstated: vec![feature("2"), feature("3")],
    };
    let notes = notes(&converted);
    assert_eq!(notes.len(), 2);
    assert!(notes
        .iter()
        .all(|note| note.code == SldprtLossCode::DesignSheetConvertUnread.kind()));
    assert!(notes[0]
        .message
        .contains("sldprt:model:feature#1 (a bend states its own radius)"));
    assert!(notes[1].message.starts_with("2 sheet-metal conversions"));
}
