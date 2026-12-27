// SPDX-License-Identifier: Apache-2.0

use super::check_annotations;
use crate::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::{NativeNamespace, NativeRecord};
use serde_json::{Map, Value};

#[test]
fn model_entity_wins_when_native_id_collides() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let id = ir.geometry.points[0].id.as_str().to_owned();
    let mut namespace = NativeNamespace::default();
    namespace.arenas_mut().insert(
        cadmpeg_core::nonblank_literal!("records"),
        vec![NativeRecord::new(
            cadmpeg_ir::ids::Identity::new(id.clone()).expect("valid identity"),
            Map::from_iter([("native_only".into(), Value::Bool(true))]),
        )
        .expect("valid native identity")],
    );
    *ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("collision")) = namespace;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let all_ids = super::BorrowedIdentities::build(|add| add(id.as_str(), ()));
    let mut builder = cadmpeg_ir::AnnotationBuilder::new();
    builder.derived(&id, "position").unwrap();
    builder.derived(&id, "native_only").unwrap();
    let mut findings = Vec::new();
    check_annotations(
        &ctx,
        cadmpeg_ir::document::native_view::NativeView::new(&ir, None),
        &builder.build(),
        &all_ids,
        &mut findings,
    )
    .unwrap();
    assert!(!findings.iter().any(|finding| finding.rule.as_str()
        == "annotations_native.exactness-field-path-does-not-resolve"
        && finding.message.contains("`position`")));
    assert!(findings.iter().any(|finding| finding.rule.as_str()
        == "annotations_native.exactness-field-path-does-not-resolve"
        && finding.message.contains("`native_only`")));
}

#[test]
fn unresolved_unknown_record_link_is_reported_once() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.set_native_unknowns(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "test",
        &[cadmpeg_ir::NativeUnknownRecord {
            links: vec!["test:model:missing#0".try_into().unwrap()],
            ..cadmpeg_ir::NativeUnknownRecord::new(
                cadmpeg_ir::ids::UnknownId::mint("test:model:unknown#0").expect("valid identity"),
            )
        }],
    )
    .expect("store unknown record");

    let findings = validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings;
    let reported = findings
        .iter()
        .filter(|finding| {
            finding.check == Check::NativeLinks
                && finding.rule.as_str() == "annotations_native.native-record-link-does-not-resolve"
                && finding.message.contains("test:model:missing#0")
        })
        .collect::<Vec<_>>();
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].entity.as_deref(), Some("test:model:unknown#0"));
}

#[test]
fn complete_document_native_link_validation_reports_malformed_shapes() {
    for links in [
        cadmpeg_core::json!(null),
        cadmpeg_core::json!(true),
        cadmpeg_core::json!(3),
        cadmpeg_core::json!("test:model:body#0"),
        cadmpeg_core::json!({}),
        cadmpeg_core::json!([null]),
        cadmpeg_core::json!([false]),
        cadmpeg_core::json!([3]),
        cadmpeg_core::json!([{}]),
        cadmpeg_core::json!([[]]),
    ] {
        let mut wire = json::to_value(unit_cube().unwrap()).unwrap();
        wire["native"] = cadmpeg_core::json!({"test": {"unknowns": [{
            "id": "test:source:unknown#malformed", "links": links
        }]}});
        let ir = cadmpeg_ir::CadIr::from_json(&wire.to_string()).unwrap();
        let findings = validate_neutral(&ir)
            .expect("validate the neutral model")
            .findings;
        let found = findings
            .iter()
            .filter(|finding| {
                finding.check == Check::NativeLinks
                    && finding.entity.as_deref() == Some("test:source:unknown#malformed")
            })
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1, "{findings:?}");
    }
}

#[test]
fn codec_owned_link_payloads_do_not_inherit_unknown_record_shape() {
    for links in [
        cadmpeg_core::json!(null),
        cadmpeg_core::json!(false),
        cadmpeg_core::json!(3),
        cadmpeg_core::json!("source-specific value"),
        cadmpeg_core::json!({"target": 42}),
        cadmpeg_core::json!([null]),
        cadmpeg_core::json!([{"object": "source-object", "subelements": ["Face1"]}]),
        cadmpeg_core::json!(["source-specific value", {"row": 7}]),
    ] {
        let mut wire = json::to_value(unit_cube().unwrap()).unwrap();
        wire["native"] = cadmpeg_core::json!({"test": {"properties": [{
            "id": "test:native:property#links", "links": links
        }]}});
        let ir = cadmpeg_ir::CadIr::from_json(&wire.to_string()).unwrap();
        let findings = validate_neutral(&ir)
            .expect("validate the neutral model")
            .findings;
        assert!(
            findings
                .iter()
                .all(|finding| finding.check != Check::NativeLinks),
            "{findings:?}"
        );
        assert_eq!(json::to_value(&ir).unwrap()["native"], wire["native"]);
    }
}

#[test]
fn native_annotation_paths_report_only_unresolvable_paths() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let id = "test:native:record#payload";
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("test"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![NativeRecord::new(
                cadmpeg_ir::ids::Identity::new(id).unwrap(),
                Map::from_iter([
                    (
                        "payload".into(),
                        Value::Array((0..3).map(Value::from).collect()),
                    ),
                    (
                        "nested".into(),
                        cadmpeg_core::json!({"null": null, "rows": [{"value": true}]}),
                    ),
                ]),
            )
            .unwrap()],
        );
    let mut builder = cadmpeg_ir::AnnotationBuilder::new();
    for path in [
        "id",
        "payload.2",
        "nested.null",
        "nested.rows.0.value",
        "payload.3",
        "missing",
        "id.child",
    ] {
        builder.derived(id, path).unwrap();
    }
    let annotations = builder.build();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let all_ids = super::BorrowedIdentities::build(|add| add(id, ()));
    let mut findings = Vec::new();
    check_annotations(
        &ctx,
        cadmpeg_ir::document::native_view::NativeView::new(&ir, None),
        &annotations,
        &all_ids,
        &mut findings,
    )
    .unwrap();
    assert_eq!(findings.len(), 3);
    for path in ["payload.3", "missing", "id.child"] {
        assert!(findings.iter().any(|finding| {
            finding.rule.as_str() == "annotations_native.exactness-field-path-does-not-resolve"
                && finding.message.contains(&format!("`{path}`"))
        }));
    }
}

#[test]
fn many_native_annotation_paths_parse_their_record_once() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    const FIELDS: usize = 1 << 14;
    let id = "test:native:record#wide";
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("test"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![NativeRecord::new(
                cadmpeg_ir::ids::Identity::new(id).unwrap(),
                (0..FIELDS)
                    .map(|index| (format!("field{index:05}"), Value::from(index)))
                    .collect(),
            )
            .unwrap()],
        );
    let mut builder = cadmpeg_ir::AnnotationBuilder::new();
    for index in 0..FIELDS {
        builder.derived(id, &format!("field{index:05}")).unwrap();
    }
    builder.derived(id, "field99999").unwrap();
    let annotations = builder.build();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let all_ids = super::BorrowedIdentities::build(|add| add(id, ()));
    let mut findings = Vec::new();
    check_annotations(
        &ctx,
        cadmpeg_ir::document::native_view::NativeView::new(&ir, None),
        &annotations,
        &all_ids,
        &mut findings,
    )
    .unwrap();
    let messages: Vec<_> = findings
        .iter()
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(
        messages,
        ["exactness field path `field99999` does not resolve"]
    );
}

#[test]
fn a_native_record_links_no_neutral_record_while_a_stub_may() {
    let cube = unit_cube().unwrap();
    let face = cube.geometry.faces[0].id.as_str().to_owned();
    let native_links = |links: serde_json::Value| {
        let mut wire = json::to_value(&cube).unwrap();
        wire["native"] = cadmpeg_core::json!({"test": {
            "properties": [
                {"id": "test:native:property#a", "links": links},
                {"id": "test:native:property#b", "links": []}
            ],
            "unknowns": [{"id": "test:source:unknown#stub", "links": [face]}]
        }});
        let ir = cadmpeg_ir::CadIr::from_json(&wire.to_string()).unwrap();
        validate_neutral(&ir)
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.check == Check::NativeLinks)
            .collect::<Vec<_>>()
    };

    let findings = native_links(cadmpeg_core::json!(["test:native:property#b"]));
    assert!(findings.is_empty(), "{findings:?}");

    let findings = native_links(cadmpeg_core::json!([face]));
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        findings[0].entity.as_deref(),
        Some("test:native:property#a")
    );
    assert_eq!(
        findings[0].rule.as_str(),
        "annotations_native.native-record-link-names-neutral-record",
        "{findings:?}"
    );
}

#[test]
fn a_field_path_of_a_stub_names_its_id_or_a_link_that_it_holds() {
    let ir = unit_cube().unwrap();
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    let stub = |id: &str, links| {
        cadmpeg_ir::native::unknown::UnknownRecord::retained(
            id.try_into().unwrap(),
            0,
            vec![1],
            links,
        )
    };
    let stubs = [
        stub("test:source:unknown#linked", vec![face]),
        stub("test:source:unknown#plain", Vec::new()),
    ];
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (id, path, resolves) in [
        ("test:source:unknown#linked", "id", true),
        ("test:source:unknown#linked", "links", true),
        ("test:source:unknown#linked", "links.0", true),
        ("test:source:unknown#linked", "links.1", false),
        ("test:source:unknown#linked", "offset", false),
        ("test:source:unknown#plain", "id", true),
        ("test:source:unknown#plain", "links", false),
    ] {
        let mut builder = cadmpeg_ir::AnnotationBuilder::new();
        builder.derived(id, path).unwrap();
        let all_ids = super::BorrowedIdentities::build(|add| add(id, ()));
        let mut findings = Vec::new();
        check_annotations(
            &ctx,
            cadmpeg_ir::document::native_view::NativeView::new(
                &ir,
                Some(("test", &stubs, &[0, 1])),
            ),
            &builder.build(),
            &all_ids,
            &mut findings,
        )
        .unwrap();
        assert_eq!(findings.is_empty(), resolves, "{id} {path}: {findings:?}");
    }
}

fn cube_with_vertex_state() -> (cadmpeg_ir::CadIr, cadmpeg_ir::design::ids::EvaluationId) {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let id = cadmpeg_ir::design::ids::EvaluationId::mint("test:design:evaluation#1").unwrap();
    let mut records = cadmpeg_ir::document::Topology::default();
    records.vertices.push(ir.geometry.vertices[0].clone());
    ir.design.evaluations.push(Evaluation {
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records,
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            id.clone(),
            cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:definition#1").unwrap(),
            cadmpeg_ir::design::refs::Evaluated::Tool(
                cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#1").unwrap(),
            ),
            EvaluationStatus::Current,
        )
    });
    (ir, id)
}

fn annotation_findings(
    ir: &cadmpeg_ir::CadIr,
    annotations: cadmpeg_ir::Annotations,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    let mut source_fidelity = cadmpeg_ir::SourceFidelity::new(
        cadmpeg_ir::hash::digest::Sha256Digest::digest(b"test source"),
    );
    source_fidelity.annotations = annotations;
    crate::validate::validate_neutral_with_source_fidelity(ir, &source_fidelity)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Annotations)
        .collect()
}

#[test]
fn a_key_qualified_by_an_evaluation_resolves_to_its_delta_record() {
    let (ir, evaluation) = cube_with_vertex_state();
    let vertex = &ir.geometry.vertices[0].id;
    let key = cadmpeg_ir::annotations::AnnotationKey::in_delta(&evaluation, vertex);
    let stream =
        cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:source"));
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    annotations.note(&key, &stream, 0, None);
    annotations.derived(&key, "point").unwrap();
    annotations.derived(vertex, "point").unwrap();
    let findings = annotation_findings(&ir, annotations.build());
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn a_qualified_key_outside_every_delta_is_reported_like_a_dangling_key() {
    let (ir, evaluation) = cube_with_vertex_state();
    let vertex = &ir.geometry.vertices[0].id;
    let other = cadmpeg_ir::design::ids::EvaluationId::mint("test:design:evaluation#2").unwrap();
    let keys = [
        cadmpeg_ir::annotations::AnnotationKey::in_delta(&other, vertex).to_string(),
        cadmpeg_ir::annotations::AnnotationKey::in_delta(&evaluation, &ir.geometry.edges[0].id)
            .to_string(),
        format!("{}  {vertex}", evaluation.as_str()),
        format!(" {vertex}"),
        format!("{} ", evaluation.as_str()),
    ];
    let stream =
        cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:source"));
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    for key in &keys {
        annotations.note(key, &stream, 0, None);
        annotations.exactness(key, cadmpeg_ir::Exactness::Inferred);
    }
    let findings = annotation_findings(&ir, annotations.build());
    for key in &keys {
        for rule in [
            "annotations_native.provenance-key-does-not-resolve-entity",
            "annotations_native.exactness-key-does-not-resolve-entity",
        ] {
            assert!(
                findings.iter().any(|finding| {
                    finding.severity == cadmpeg_ir::report::Severity::Error
                        && finding.entity.as_deref() == Some(key.as_str())
                        && finding.rule.as_str() == rule
                }),
                "{key}: {rule}: {findings:?}"
            );
        }
    }
    assert_eq!(findings.len(), 2 * keys.len(), "{findings:?}");
}

#[test]
fn a_field_path_of_a_delta_record_is_checked_against_that_record() {
    let (ir, evaluation) = cube_with_vertex_state();
    let key =
        cadmpeg_ir::annotations::AnnotationKey::in_delta(&evaluation, &ir.geometry.vertices[0].id);
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    annotations.derived(&key, "not_a_serialized_field").unwrap();
    let findings = annotation_findings(&ir, annotations.build());
    assert!(
        matches!(findings.as_slice(), [finding]
            if finding.severity == cadmpeg_ir::report::Severity::Warning
                && finding.rule.as_str() == "annotations_native.exactness-field-path-does-not-resolve"
                && finding.message.contains("`not_a_serialized_field`")),
        "{findings:?}"
    );
}

#[test]
fn keys_of_design_records_resolve() {
    let ir = cadmpeg_ir::test_support::design::document();
    let named = [
        "test:design:feature#extrude",
        "test:design:evaluation#after-extrude",
    ];
    let absent = "test:design:feature#absent";
    let stream =
        cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:source"));
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    for key in named.into_iter().chain([absent]) {
        annotations.note(key, &stream, 0, None);
        annotations.exactness(key, cadmpeg_ir::Exactness::Inferred);
    }
    let findings = annotation_findings(&ir, annotations.build());
    for rule in [
        "annotations_native.provenance-key-does-not-resolve-entity",
        "annotations_native.exactness-key-does-not-resolve-entity",
    ] {
        assert!(
            findings.iter().any(|finding| {
                finding.severity == cadmpeg_ir::report::Severity::Error
                    && finding.entity.as_deref() == Some(absent)
                    && finding.rule.as_str() == rule
            }),
            "{rule}: {findings:?}"
        );
    }
    assert_eq!(findings.len(), 2, "{findings:?}");
}

#[test]
fn a_field_path_of_a_design_record_is_checked_against_that_record() {
    let ir = cadmpeg_ir::test_support::design::document();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    annotations
        .derived("test:design:feature#extrude", "definition")
        .unwrap();
    annotations
        .derived("test:design:feature#fillet", "not_a_serialized_field")
        .unwrap();
    let findings = annotation_findings(&ir, annotations.build());
    assert!(
        matches!(findings.as_slice(), [finding]
            if finding.severity == cadmpeg_ir::report::Severity::Warning
                && finding.entity.as_deref() == Some("test:design:feature#fillet")
                && finding.rule.as_str() == "annotations_native.exactness-field-path-does-not-resolve"
                && finding.message.contains("`not_a_serialized_field`")),
        "{findings:?}"
    );
}

#[test]
fn a_field_path_at_a_definition_id_names_a_field_of_the_definition_or_its_scope() {
    let ir = cadmpeg_ir::test_support::design::document();
    let definition = "test:design:definition#part";
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    for field in ["active_arrangements", "kind", "not_a_serialized_field"] {
        annotations.derived(definition, field).unwrap();
    }
    let findings = annotation_findings(&ir, annotations.build());
    assert!(
        matches!(findings.as_slice(), [finding]
            if finding.severity == cadmpeg_ir::report::Severity::Warning
                && finding.entity.as_deref() == Some(definition)
                && finding.rule.as_str() == "annotations_native.exactness-field-path-does-not-resolve"
                && finding.message.contains("`not_a_serialized_field`")),
        "{findings:?}"
    );
}

#[test]
fn validate_annotations_streams_deltas_with_identical_findings_and_charges() {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let vertex = ir.geometry.vertices[0].clone();
    let vertex_id = vertex.id.clone();
    let mut eval_ids = Vec::new();
    for idx in 0..5 {
        let id =
            cadmpeg_ir::design::ids::EvaluationId::mint(format!("test:design:evaluation#{idx}"))
                .unwrap();
        let mut records = cadmpeg_ir::document::Topology::default();
        records.vertices.push(vertex.clone());
        if idx == 0 {
            let mut duplicate = vertex.clone();
            duplicate.point = ir.geometry.points[1].id.clone();
            records.vertices.push(duplicate);
        }
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records,
                    ..StateDelta::default()
                },
            }),
            ..Evaluation::new(
                id.clone(),
                cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:definition#1").unwrap(),
                cadmpeg_ir::design::refs::Evaluated::Tool(
                    cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#1").unwrap(),
                ),
                EvaluationStatus::Current,
            )
        });
        eval_ids.push(id);
    }

    let mut builder = cadmpeg_ir::AnnotationBuilder::new();
    for (idx, eval_id) in eval_ids.iter().enumerate() {
        let key = cadmpeg_ir::annotations::AnnotationKey::in_delta(eval_id, &vertex_id);
        builder.derived(&key, "point").unwrap();
        if idx % 2 == 1 {
            builder.derived(&key, "missing_delta_field").unwrap();
        }
    }
    let annotations = builder.build();
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut findings = Vec::new();
    crate::validate::validate_annotations(
        &ctx,
        &index,
        &annotations,
        std::iter::empty(),
        &mut findings,
    )
    .unwrap();
    assert_eq!(findings.len(), 2, "{findings:?}");
    for idx in [1_usize, 3] {
        let expected_entity =
            cadmpeg_ir::annotations::AnnotationKey::in_delta(&eval_ids[idx], &vertex_id)
                .to_string();
        assert!(
            findings.iter().any(|finding| {
                finding.entity.as_deref() == Some(expected_entity.as_str())
                    && finding.rule.as_str()
                        == "annotations_native.exactness-field-path-does-not-resolve"
                    && finding.message.contains("`missing_delta_field`")
            }),
            "{findings:?}"
        );
    }

    let mut tight_policy = cadmpeg_core::decode::DecodePolicy::service();
    tight_policy.limits.max_recursion_depth = 1;
    let tight_arena = cadmpeg_core::decode::DecodeArena::new();
    let (tight_ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &tight_arena, &tight_policy)
            .unwrap();
    let mut tight_findings = Vec::new();
    let err = crate::validate::validate_annotations(
        &tight_ctx,
        &index,
        &annotations,
        std::iter::empty(),
        &mut tight_findings,
    )
    .expect_err("tight recursion depth must refuse delta projection");
    assert!(
        matches!(
            err,
            cadmpeg_core::CodecError::ResourceLimit(limit)
                if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
        ),
        "{err:?}"
    );
}
