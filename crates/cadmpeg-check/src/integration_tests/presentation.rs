// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{FaceId, LayerId};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::test_support::presentation::layer;

fn layered(key: &str, name: &str, item: PresentationItem) -> CadIr {
    let mut held = layer(key, None, None);
    held.name = name.into();
    held.items.insert(item.into());
    let mut ir = CadIr::empty();
    ir.model.presentation_layers.push(held);
    ir
}

#[track_caller]
fn assert_source_layer_validates(key: &str, name: &str) {
    let item = PresentationItem::Source {
        source_id: cadmpeg_core::nonblank_literal!("#{}", 42),
    };
    let mut ir = layered(key, name, item);
    cadmpeg_ir::examples::add_document_root(&mut ir);
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn empty_layer_name_is_valid() {
    assert_source_layer_validates("unnamed", "");
}

#[test]
fn missing_typed_layer_item_is_invalid() {
    let item = PresentationItem::Face {
        face: FaceId::mint("test:model:face#missing").expect("valid identity"),
    };
    let ir = layered("missing", "missing", item);
    let findings: Vec<_> = validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::ReferentialIntegrity
                && finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                && finding.missing.as_deref() == Some("test:model:face#missing")
        })
        .collect();
    assert_eq!(findings.len(), 1, "{findings:#?}");
    assert_eq!(
        findings[0].message,
        "references missing face `test:model:face#missing`"
    );
}

#[test]
fn a_layer_parent_resolves() {
    let unresolved = |ir: &CadIr| {
        validate_neutral(ir)
            .expect("validate the neutral model")
            .findings
            .iter()
            .any(|finding| {
                finding.check == Check::ReferentialIntegrity
                    && finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                    && finding.missing.as_deref() == Some("test:presentation:layer#a")
                    && finding.message
                        == "references missing presentation layer `test:presentation:layer#a`"
            })
    };
    let mut ir = CadIr::empty();
    ir.model.presentation_layers = vec![layer("b", Some("a"), None)];
    assert!(unresolved(&ir));
    ir.model
        .presentation_layers
        .insert(0, layer("a", None, None));
    assert!(!unresolved(&ir));
}

#[test]
fn layer_parents_form_no_cycle() {
    let on_cycle = |ir: &CadIr| {
        let mut layers: Vec<String> = validate_neutral(ir)
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| {
                finding.severity == cadmpeg_ir::report::Severity::Error
                    && finding.message == "presentation layer is its own ancestor through `parent`"
            })
            .filter_map(|finding| finding.entity)
            .collect();
        layers.sort_unstable();
        layers
    };
    let mut ir = CadIr::empty();
    ir.model.presentation_layers = vec![
        layer("a", Some("c"), None),
        layer("b", Some("a"), None),
        layer("c", Some("b"), None),
        layer("d", Some("a"), None),
    ];
    assert_eq!(
        on_cycle(&ir),
        [
            "test:presentation:layer#a",
            "test:presentation:layer#b",
            "test:presentation:layer#c",
        ]
    );
    ir.model.presentation_layers[0].parent = None;
    assert!(on_cycle(&ir).is_empty());
    ir.model.presentation_layers[3].parent =
        Some(LayerId::mint("test:presentation:layer#d".to_owned()).unwrap());
    assert_eq!(on_cycle(&ir), ["test:presentation:layer#d"]);
}
