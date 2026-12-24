// SPDX-License-Identifier: Apache-2.0
//! A part beside an external document that no occurrence places.

use super::stored_base::{append_body, box_geometry};
use super::*;
use crate::integration_tests::sketch_writer::dependency_cut_ir;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};

/// `base` with an external document that no occurrence places.
fn with_source(base: &CadIr) -> CadIr {
    let mut ir = base.clone();
    let mut source = ProductDefinition::new(
        "synthetic:test:product#source".try_into().unwrap(),
        Storage::External(ExternalDocument::default()),
    );
    source.label = Some("Source".to_owned());
    ir.model.product_definitions.push(source);
    ir
}

fn build(ir: &CadIr) -> Result<BuiltDocument, CodecError> {
    build_document(ir, Encoding::Json, Some(test_step_exporter))
}

/// The document of `built` without its components and without the text of an
/// imported STEP file, which has a time.
fn part(built: &BuiltDocument) -> Value {
    let mut document = built.document.clone();
    for feature in document["features"].as_array_mut().unwrap() {
        feature.as_object_mut().unwrap().remove("step");
    }
    document.as_object_mut().unwrap().remove("components");
    document
}

fn source_component() -> Value {
    json!([{"id": 1, "name": "Source", "parent": 0}])
}

/// States that the geometry of `ir` is current after its last feature.
fn state_current(mut ir: CadIr) -> CadIr {
    let last = ir.design.features.last().unwrap().id.clone();
    ir.design.scopes[0].current = vec![CurrentState {
        at: Position::After(Member::Feature(last)),
        bodies: ir.model.product_definitions[0].bodies.clone(),
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
    ir
}

/// A part of one feature and two bodies, of which no state is stated.
fn two_bodies() -> CadIr {
    let mut ir = design::cube_with_extrusion();
    append_body(&mut ir, box_geometry([5.0, 5.0, 5.0], [30.0, 0.0, 0.0]));
    ir
}

/// The features of a part, and the import at a feature without a form, do not
/// depend on an external document that no occurrence places.
#[test]
fn an_unplaced_external_document_adds_only_its_component_to_a_part() {
    for (base, imports) in [
        (design::cube_with_extrusion(), 0),
        (state_current(two_bodies()), 0),
        (dependency_cut_ir(), 1),
    ] {
        let expected = build(&base).unwrap();
        assert_eq!(expected.frozen_imports, imports);
        assert!(expected.document.get("components").is_none());
        let built = build(&with_source(&base)).unwrap();
        assert_eq!(built.frozen_imports, imports);
        assert_eq!(built.document["components"], source_component());
        assert_eq!(part(&built), part(&expected));
        assert_eq!(built.losses, expected.losses);
    }
}

/// A part whose features make no body is imported beside its external document.
#[test]
fn a_part_that_no_feature_makes_is_imported_beside_an_external_document() {
    let mut marked = design::cube();
    design::push_feature(
        &mut marked,
        "Canvas",
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("test:canvas"),
            marker: Some(TimelineMarker::ReferenceImage),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
    );
    for base in [design::cube(), state_current(marked)] {
        let built = build(&with_source(&base)).unwrap();
        assert_eq!(built.frozen_imports, 1);
        assert_eq!(built.document["features"][0]["type"], "import");
        assert_eq!(built.document["body_components"], json!({"Body1": 0}));
        assert_eq!(built.document["components"], source_component());
    }
}

/// A body that no state of the history holds is not left out: the document is
/// refused, or it imports each body that the design states as current.
#[test]
fn a_body_outside_the_history_is_not_left_out_beside_an_external_document() {
    let mut cut = dependency_cut_ir();
    append_body(&mut cut, design::cube().geometry);
    for (ir, refusal) in [
        (&two_bodies(), "has bodies without a producing feature"),
        (&cut, "requires the final current body set"),
    ] {
        let Err(CodecError::NotImplemented(reason)) = build(&with_source(ir)) else {
            panic!("a body is outside the history")
        };
        assert!(reason.ends_with(refusal), "{reason}");
    }
    let built = build(&with_source(&state_current(cut))).unwrap();
    let [import] = built.document["features"].as_array().unwrap().as_slice() else {
        panic!("one import: {}", built.document)
    };
    assert_eq!(import["body_names"], json!(["Body1", "Body2"]));
}

/// The import of each component takes only the points that its bodies use, and
/// the import of a part takes every point.
#[test]
fn a_part_that_is_refused_is_imported_beside_an_external_document() {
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
    let base = state_current(base);
    let build = |ir: &CadIr| build_document(ir, Encoding::Json, Some(without_free_points));
    assert!(matches!(build(&base), Err(CodecError::NotImplemented(_))));
    let built = build(&with_source(&base)).unwrap();
    assert_eq!(built.frozen_imports, 1);
    assert_eq!(built.document["features"][0]["type"], "import");
}
