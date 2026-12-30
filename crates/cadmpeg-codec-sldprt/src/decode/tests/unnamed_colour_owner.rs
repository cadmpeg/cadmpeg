// SPDX-License-Identifier: Apache-2.0
//! A color whose owner the file leaves unnamed.

use super::super::{retain_unresolved_appearance, DisplayAppearanceIndex};
use crate::appearance::UnresolvedAppearanceBinding;
use cadmpeg_ir::document::CadIr;
use std::collections::HashSet;

fn retained(identity: &str) -> CadIr {
    let mut ir = CadIr::empty();
    let mut display = DisplayAppearanceIndex::from_ir(&ir);
    retain_unresolved_appearance(
        &mut ir,
        &UnresolvedAppearanceBinding {
            owner_class: "moExtrusion_c".to_owned(),
            identity: identity.to_owned(),
            appearance_index: 0,
            reason: "test".to_owned(),
            source_offset: 420,
            packed_hex: Some("000000ff".to_owned()),
        },
        &mut HashSet::default(),
        &mut HashSet::default(),
        &mut display,
    );
    ir
}

#[test]
fn an_unnamed_colour_owner_is_identified_by_its_record() {
    for (identity, source) in [
        ("", "moExtrusion_c@420"),
        (" ", "moExtrusion_c@420"),
        ("Boss", "Boss"),
    ] {
        let ir = retained(identity);
        let [binding] = ir.model.appearance_bindings.as_slice() else {
            panic!("one binding")
        };
        assert_eq!(binding.source_entity_id.as_deref(), Some(source));
        let findings = cadmpeg_check::validate::validate_neutral(&ir).expect("validate");
        assert!(
            !format!("{findings:?}").contains("source_entity_id"),
            "{findings:?}"
        );
    }
}
