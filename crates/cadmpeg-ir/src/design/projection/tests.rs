// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;

use super::project_layer;
use crate::design::scope::DesignScope;
use crate::ids::ProductDefinitionId;
use crate::products::{ExternalDocument, ProductDefinition};
use crate::report::loss::LossNote;
use crate::report::Severity;
use crate::unknown::part::{record_undecoded_kind, record_unreadable_kind};
use crate::CadIr;

fn definition(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("test:model:product-definition#{key}")).expect("valid id")
}

fn scope(definition: ProductDefinitionId) -> DesignScope {
    DesignScope {
        definition,
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    }
}

fn kept_loss() -> LossNote {
    LossNote::new(record_unreadable_kind(), "an earlier loss")
}

#[test]
fn a_failed_projection_leaves_the_document_as_it_was_with_one_loss() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = crate::examples::unit_cube().expect("cube fixture");
    let geometry = ir.geometry.clone();
    let model = ir.model.clone();
    let mut losses = vec![kept_loss()];
    project_layer(
        &ctx,
        &cadmpeg_core::codec_id!("test"),
        &mut ir,
        &mut losses,
        |ir, losses| {
            let root = definition("root");
            ir.model.product_definitions.push(ProductDefinition::root(
                root.clone(),
                ExternalDocument::default(),
            ));
            ir.design.scopes.push(scope(root));
            losses.push(kept_loss());
            Err::<(), _>(CodecError::malformed("the third record has no frame"))
        },
    )
    .expect("a record error does not end the session");
    assert_eq!(ir.geometry, geometry);
    assert_eq!(ir.model, model);
    assert_eq!(ir.design.entity_count(), 0);
    assert_eq!(losses.len(), 2);
    assert_eq!(losses[0], kept_loss());
    assert_eq!(losses[1].code, record_undecoded_kind());
    assert_eq!(losses[1].severity, Severity::Warning);
    assert_eq!(
        losses[1].message,
        "test v11 design layer is not stated: malformed container: the third record has no frame"
    );
    ctx.finish_session()
        .expect("a record error does not fuse the session");
}

/// The name belongs to the feature, the one tree node (§6.1). A sketch name
/// that differs from it stays beside it, and a sketch inside a feature of
/// another operation keeps its own.
#[test]
fn a_sketch_feature_takes_the_name_of_its_sketch() {
    use crate::design::feature::{FeatureOperation, OperationFamily};
    use crate::design::ops::sketch::{SketchSolve, SpatialSketch};
    use crate::design::options::NativeOption;
    use crate::test_support::design as fixture;

    let mut design = crate::document::Design::default();
    for (key, owner_name, sketch_feature) in [
        ("unnamed", None, true),
        ("same", Some("Sketch1"), true),
        ("other", Some("Sketch2"), true),
        ("hole", None, false),
    ] {
        let sketch: crate::design::ids::SpatialSketchId = fixture::id("spatial-sketch", key);
        let mut feature = fixture::unresolved(key, OperationFamily::Hole);
        feature.name = owner_name.map(str::to_owned);
        if sketch_feature {
            feature.definition.operation = FeatureOperation::SpatialSketch(sketch.clone());
        }
        design.spatial_sketches.push(SpatialSketch {
            id: sketch,
            owner: feature.id.clone(),
            name: Some("Sketch1".to_owned()),
            solve: SketchSolve {
                state: None,
                status: crate::design::evaluation::EvaluationStatus::Current,
            },
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
            native_ref: None,
        });
        design.features.push(feature);
    }
    super::name_sketch_owners(&mut design, &cadmpeg_core::codec_id!("test"));
    let names = design
        .features
        .iter()
        .zip(&design.spatial_sketches)
        .map(|(feature, sketch)| (feature.name.as_deref(), sketch.name.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            (Some("Sketch1"), None),
            (Some("Sketch1"), None),
            (Some("Sketch2"), None),
            (None, Some("Sketch1")),
        ]
    );
    let settings = design
        .spatial_sketches
        .iter()
        .map(|sketch| {
            sketch
                .source_settings
                .get(&crate::codec_name!("test:sketch_name"))
        })
        .collect::<Vec<_>>();
    let other = NativeOption::Text(crate::design::dimension::Dimension::Literal(
        cadmpeg_core::nonblank_literal!("Sketch1"),
    ));
    assert_eq!(settings, [None, None, Some(&other), None]);
}

#[test]
fn an_error_that_ends_the_session_ends_the_decode() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let error = project_layer(
        &ctx,
        &cadmpeg_core::codec_id!("test"),
        &mut ir,
        &mut losses,
        |_, _| Err::<(), _>(CodecError::Io(std::io::Error::other("source closed"))),
    )
    .expect_err("I/O ends the session");
    assert!(matches!(error, CodecError::Io(_)));
}

#[test]
fn a_failed_projection_restores_other_model_arenas() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = crate::examples::unit_cube().expect("cube fixture");
    let model = ir.model.clone();
    let mut losses = Vec::new();
    let occ_id: crate::ids::OccurrenceId =
        crate::ids::OccurrenceId::mint("test:model:occurrence#a").expect("valid id");
    project_layer(
        &ctx,
        &cadmpeg_core::codec_id!("test"),
        &mut ir,
        &mut losses,
        |ir, _| {
            let root = definition("root");
            let child = definition("child");
            ir.model.product_definitions.push(ProductDefinition::root(
                root.clone(),
                ExternalDocument::default(),
            ));
            ir.model.product_definitions.push(ProductDefinition::root(
                child.clone(),
                ExternalDocument::default(),
            ));
            ir.model.occurrences.push(crate::products::Occurrence::new(
                occ_id.clone(),
                child,
                Some(crate::transform::Transform::identity()),
            ));
            Err::<(), _>(CodecError::malformed("boom"))
        },
    )
    .expect("part error does not end session");
    assert_eq!(ir.model, model);
}
