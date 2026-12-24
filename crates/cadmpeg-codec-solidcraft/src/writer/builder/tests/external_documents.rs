// SPDX-License-Identifier: Apache-2.0
//! External documents beside the parts of an exported document.

use super::assembly_unlock::independent_component;
use super::*;
use crate::integration_tests::sketch_writer::dependency_cut_ir;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};

/// `base` with an external document that no occurrence places.
fn with_source(base: &CadIr) -> CadIr {
    let mut ir = base.clone();
    ir.model.product_definitions.push(ProductDefinition::new(
        "synthetic:test:product#source".try_into().unwrap(),
        Storage::External(ExternalDocument::default()),
    ));
    ir
}

/// The records of `built`, without the product name of an imported STEP file
/// and without the components.
fn records(built: &BuiltDocument) -> Value {
    let mut document = built.document.clone();
    for feature in document["features"].as_array_mut().unwrap() {
        feature.as_object_mut().unwrap().remove("step");
    }
    let document_fields = document.as_object_mut().unwrap();
    document_fields.remove("components");
    document_fields.remove("body_components");
    document
}

/// An external document that no occurrence places has no body and no scope, so
/// its component changes no feature.
#[test]
fn an_unplaced_external_document_changes_no_feature() {
    for base in [
        design::cube_with_extrusion(),
        independent_component(),
        dependency_cut_ir(),
    ] {
        let ir = with_source(&base);
        let expected = build_document(&base, Encoding::Json, Some(test_step_exporter)).unwrap();
        let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
        assert_eq!(records(&built), records(&expected));
        let components = |built: &BuiltDocument| {
            let components = built.document.get("components");
            components.map_or(0, |records| records.as_array().unwrap().len())
        };
        assert_eq!(components(&built), components(&expected) + 1);
        let unlinked = |built: &BuiltDocument| {
            let code = SolidcraftLossCode::WriterExternalDocumentUnlinked.kind();
            built.losses.iter().filter(|loss| loss.code == code).count()
        };
        assert_eq!((unlinked(&expected), unlinked(&built)), (0, 1));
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

/// The bodies of a part without a feature are imported beside the component of
/// an external document, as those of an assembly are.
#[test]
fn a_part_without_a_feature_is_imported_beside_an_external_document() {
    let ir = with_source(&design::cube());
    let built = build_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert_eq!(built.frozen_imports, 1);
    let import = &built.document["features"][0];
    assert_eq!(import["type"], "import");
    assert_eq!(import["body_names"], json!(["Body1"]));
    assert_eq!(built.document["body_components"], json!({"Body1": 0}));
}

/// An external document does not replace the refusal of the part.
#[test]
fn an_external_document_keeps_the_refusal_of_the_part() {
    let mut base = dependency_cut_ir();
    base.design.evaluations[0].status = EvaluationStatus::Stale;
    let refusal = |ir: &CadIr| {
        let Err(CodecError::NotImplemented(reason)) =
            build_document(ir, Encoding::Json, Some(test_step_exporter))
        else {
            panic!("the history has no cut")
        };
        reason
    };
    assert_eq!(refusal(&with_source(&base)), refusal(&base));
}
