// SPDX-License-Identifier: Apache-2.0
//! External documents beside the parts of an exported document.

use super::assembly_unlock::independent_component;
use super::*;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};

/// An external document that no occurrence places has no body and no scope, so
/// it changes neither the features nor the components of the document.
#[test]
fn an_unplaced_external_document_changes_no_feature_and_no_component() {
    for base in [design::cube(), independent_component()] {
        let mut ir = base.clone();
        ir.model.product_definitions.push(ProductDefinition::new(
            "synthetic:test:product#source".try_into().unwrap(),
            Storage::External(ExternalDocument::default()),
        ));
        let expected = build_document(&base, Encoding::Json, Some(test_step_exporter)).unwrap();
        let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
        // The product name in an imported STEP file is not compared.
        let compared = |built: &BuiltDocument| {
            let mut document = built.document.clone();
            for feature in document["features"].as_array_mut().unwrap() {
                feature.as_object_mut().unwrap().remove("step");
            }
            document
        };
        assert_eq!(compared(&built), compared(&expected));
        let omitted = |built: &BuiltDocument| {
            built
                .losses
                .iter()
                .filter(|loss| {
                    loss.code == SolidcraftLossCode::WriterExternalDocumentOmitted.kind()
                })
                .count()
        };
        assert_eq!((omitted(&expected), omitted(&built)), (0, 1));
        let products = |ir: &CadIr, built: &BuiltDocument| {
            coverage(
                ir,
                false,
                &built.sketches,
                &built.omissions,
                built.document.get("components").is_some(),
            )
            .product_definitions
        };
        assert_eq!(products(&base, &expected), ArenaDisposition::Written);
        assert_eq!(products(&ir, &built), ArenaDisposition::Reported);
    }
}
