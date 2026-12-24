// SPDX-License-Identifier: Apache-2.0
//! External documents beside the parts of an exported document.

use super::assembly_unlock::independent_component;
use super::stored_base::{append_body, box_geometry};
use super::*;
use crate::integration_tests::sketch_writer::dependency_cut_ir;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::design::evaluation::CurrentState;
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

/// States that the geometry of `ir` is current after its last feature.
fn state_current(ir: &mut CadIr) {
    let last = ir.design.features.last().unwrap().id.clone();
    ir.design.scopes[0].current = vec![CurrentState {
        at: Position::After(Member::Feature(last)),
        bodies: ir.model.product_definitions[0].bodies.clone(),
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
}

fn body_losses(built: &BuiltDocument) -> usize {
    let code = SolidcraftLossCode::WriterBodyOmitted.kind();
    built.losses.iter().filter(|loss| loss.code == code).count()
}

/// The state at the cut lacks a body that no later feature makes. The import of
/// the current bodies has it, where the design states them.
#[test]
fn a_cut_that_lacks_a_body_gives_way_to_the_import_of_all_bodies() {
    let mut base = dependency_cut_ir();
    append_body(&mut base, design::cube().geometry);
    let mut ir = with_source(&base);
    let build = |ir: &CadIr| build_document(ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    let built = build(&ir);
    assert_eq!(built.document["features"].as_array().unwrap().len(), 3);
    assert_eq!(body_losses(&built), 1);
    let bodies = |ir: &CadIr, built: &BuiltDocument| {
        coverage(ir, true, &built.sketches, &built.omissions, true).bodies
    };
    assert_eq!(bodies(&ir, &built), ArenaDisposition::Reported);

    state_current(&mut ir);
    let built = build(&ir);
    let [import] = built.document["features"].as_array().unwrap().as_slice() else {
        panic!("one import: {}", built.document)
    };
    assert_eq!(import["body_names"], json!(["Body1", "Body2"]));
    assert_eq!(body_losses(&built), 0);
    assert_eq!(bodies(&ir, &built), ArenaDisposition::Written);
}

/// The features of the part have a form, and one body has no feature.
#[test]
fn a_body_without_a_feature_is_reported_beside_an_external_document() {
    let mut base = design::cube_with_extrusion();
    append_body(&mut base, box_geometry([5.0, 5.0, 5.0], [30.0, 0.0, 0.0]));
    let built = build_document(
        &with_source(&base),
        Encoding::Json,
        Some(test_step_exporter),
    )
    .unwrap();
    assert_eq!(built.frozen_imports, 0);
    let code = SolidcraftLossCode::WriterBodyOmitted.kind();
    let mut losses = built.losses.iter().filter(|loss| loss.code == code);
    let message = &losses.next().unwrap().message;
    assert!(message.contains("in the part is 2,"), "{message}");
    assert!(message.contains("written features is 1."), "{message}");
    assert!(losses.next().is_none());
}

/// The import of an assembly takes only the carriers that its bodies use.
#[test]
fn a_part_whose_history_is_refused_is_imported_as_an_assembly_is() {
    fn without_free_points(ir: &CadIr) -> Result<Vec<u8>, CodecError> {
        if ir.geometry.points.len() > ir.geometry.vertices.len() {
            return Err(refuse("a point without a vertex"));
        }
        test_step_exporter(ir)
    }
    let mut base = dependency_cut_ir();
    base.design.evaluations.clear();
    let mut free = base.geometry.points[0].clone();
    free.id = "synthetic:test:point#free".try_into().unwrap();
    base.geometry.points.push(free);
    state_current(&mut base);
    let build = |ir: &CadIr| build_document(ir, Encoding::Json, Some(without_free_points));
    assert!(matches!(build(&base), Err(CodecError::NotImplemented(_))));
    let built = build(&with_source(&base)).unwrap();
    assert_eq!(built.frozen_imports, 1);
    assert_eq!(built.document["features"][0]["type"], "import");
}
