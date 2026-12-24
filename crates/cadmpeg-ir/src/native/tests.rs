// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;

use serde::Serialize;

use crate::diff;
use crate::examples::unit_cube;
use crate::native::NativeRecord;
use crate::validate::validate_neutral;

#[test]
fn a_native_namespace_is_named_by_a_codec_id() {
    let read = |key: &str| {
        json::from_value::<crate::Native>(cadmpeg_core::json!({ key: {"records": []} }))
    };
    let native = read("fcstd").unwrap();
    assert!(native.namespace_any("fcstd").is_some());
    for key in ["", "FCStd", "my-codec", "f3d:design"] {
        assert!(read(key).is_err(), "{key:?}");
    }
}

#[test]
fn a_native_arena_is_named_by_a_non_blank_string() {
    let read =
        serde_json::from_str::<crate::native::NativeNamespace>(r#"{"records": []}"#).unwrap();
    assert_eq!(read.arenas()["records"].len(), 0);
    for blank in ["", " ", "\u{3000}"] {
        let text = cadmpeg_core::json!({ blank: [] }).to_string();
        assert!(serde_json::from_str::<crate::native::NativeNamespace>(&text).is_err());
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut namespace = crate::native::NativeNamespace::default();
        assert!(matches!(
            namespace.set_arena::<NativeRecord>(&ctx, blank, &[]),
            Err(crate::native::NativeConvertError::BlankArena(_))
        ));
        assert!(matches!(
            namespace.set_arena_records(blank, Vec::new()),
            Err(crate::native::NativeConvertError::BlankArena(_))
        ));
        assert!(namespace.arenas().is_empty());
    }
}

#[test]
fn native_record_text_refuses_the_retained_limit() {
    use std::cell::Cell;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use serde::ser::SerializeMap;

    struct CountedRecord<'a>(&'a Cell<usize>);

    impl Serialize for CountedRecord<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            self.0.set(self.0.get() + 1);
            let mut map = serializer.serialize_map(Some(2))?;
            map.serialize_entry("id", "test:native:record#first")?;
            map.serialize_entry("payload", "a retained string")?;
            map.end()
        }
    }

    let json = br#"{"id":"test:native:record#first","payload":"a retained string"}"#;
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = u64::try_from(json.len()).unwrap() - 1;
    let (limited, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let calls = Cell::new(0);
    let error = crate::native::arena_from(
        &limited,
        [Ok::<_, crate::native::NativeConvertError>(CountedRecord(
            &calls,
        ))],
    )
    .unwrap_err();
    assert_eq!(calls.get(), 1);
    let cadmpeg_core::CodecError::ResourceLimit(limit) = cadmpeg_core::CodecError::from(error)
    else {
        panic!("record text refusal must remain a resource limit")
    };
    assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
    assert_eq!(limit.operation, "serialize native record");

    let (service, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let records = crate::native::arena_from(
        &service,
        [Ok::<_, crate::native::NativeConvertError>(CountedRecord(
            &calls,
        ))],
    )
    .unwrap();
    assert_eq!(calls.get(), 2);
    assert_eq!(json::to_vec(&records[0]).unwrap(), json);
}

/// A refused record is a finding with its cause. A read that the resource
/// policy refuses says nothing about the record.
#[test]
fn a_conversion_error_is_a_finding_and_a_nested_resource_limit_is_none() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let rule = crate::rule_name!("test.native-records");
    let in_arena = |source| crate::native::NativeConvertError::Arena {
        arena: "records".into(),
        source: Box::new(source),
    };
    let finding = in_arena(crate::native::NativeConvertError::InvalidOwner(
        "test:native:record#child".into(),
    ))
    .into_finding(rule.clone(), "the namespace is invalid")
    .unwrap();
    assert_eq!(finding.rule, rule);
    assert_eq!(finding.severity, crate::report::Severity::Error);
    assert_eq!(
        finding.message,
        "the namespace is invalid: native arena records: native record has an invalid owner: \
         test:native:record#child"
    );

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    let (limited, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let limit = limited.retain_bytes(1, "a test record").unwrap_err();
    assert!(matches!(
        in_arena(crate::native::NativeConvertError::Resource(limit.into()))
            .into_finding(rule, "the namespace is invalid"),
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
}

/// Two equal identities and one identity that sorts before them.
fn sort_fixture() -> Vec<serde_json::Value> {
    vec![
        cadmpeg_core::json!({"id":"test:native:record#same","ordinal":1}),
        cadmpeg_core::json!({"id":"test:native:record#same","ordinal":2}),
        cadmpeg_core::json!({"id":"test:native:record#first","ordinal":3}),
    ]
}

#[test]
fn native_arena_refuses_the_retained_limit_on_record_text() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    let record = cadmpeg_core::json!({
        "id": "test:native:record#first",
        "payload": "a retained string"
    });
    let needed = cadmpeg_core::decode::u64_from_index(json::to_vec(&record).unwrap().len());
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = needed - 1;
    let (limited, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut namespace = crate::native::NativeNamespace::default();
    let error = namespace
        .set_arena(&limited, "records", std::slice::from_ref(&record))
        .unwrap_err();
    let cadmpeg_core::CodecError::ResourceLimit(limit) = cadmpeg_core::CodecError::from(error)
    else {
        panic!("native storage must preserve the resource refusal")
    };
    assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
    assert_eq!(limit.operation, "serialize native record");
    assert!(namespace.arenas().is_empty());

    let (service, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    namespace
        .set_arena(&service, "records", std::slice::from_ref(&record))
        .unwrap();
    assert_eq!(
        namespace.arena_as::<serde_json::Value>("records").unwrap(),
        vec![record]
    );
}

#[test]
fn native_arena_typed_load_reads_each_record() {
    let record = cadmpeg_core::json!({
        "id": "test:native:record#first",
        "payload": {"labels": ["one", "two"]}
    });
    let ctx = super::test_ctx();
    let mut namespace = crate::native::NativeNamespace::default();
    namespace
        .set_arena(&ctx, "records", std::slice::from_ref(&record))
        .unwrap();
    assert_eq!(
        namespace
            .arena_as_for_decode::<serde_json::Value>(&ctx, "records")
            .unwrap(),
        vec![record]
    );
}

#[test]
fn native_arena_stores_an_empty_arena_under_its_name() {
    let mut namespace = crate::native::NativeNamespace::default();
    namespace
        .set_arena(&super::test_ctx(), "records", &[serde_json::Value::Null; 0])
        .unwrap();
    assert_eq!(namespace.arenas()["records"].len(), 0);
}

#[test]
fn typed_native_read_errors_identify_the_arena_and_stored_record() {
    use crate::native::NativeConvertError;
    use std::error::Error;

    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Record {
        id: crate::ids::Identity,
        value: u32,
    }

    let first = "test:native:record#first";
    let refused = "test:native:record#refused";
    let mut document = crate::CadIr::empty();
    document
        .native
        .namespace_any_mut(crate::codec_id!("future"))
        .set_arena(
            &crate::native::test_ctx(),
            "records",
            &[
                cadmpeg_core::json!({"id": first, "value": 7}),
                cadmpeg_core::json!({"id": refused, "value": "not an integer"}),
            ],
        )
        .unwrap();
    let document: crate::CadIr = json::from_value(json::to_value(document).unwrap()).unwrap();
    let namespace = document.native.namespace_any("future").unwrap();
    // The iterator borrows the stored arena key, so a temporary lookup name
    // does not have to survive the iterator.
    let mut records = namespace.arena_iter_as::<Record>(&String::from("records"));
    let record = records.next().unwrap().unwrap();
    assert_eq!(record.id.as_str(), first);
    assert_eq!(record.value, 7);
    let error = records.next().unwrap().unwrap_err();
    assert!(error.to_string().contains("records"));
    assert!(error.to_string().contains(refused));
    assert!(error.source().unwrap().source().is_some());
    let NativeConvertError::Arena { arena, source } = error else {
        panic!("arena context")
    };
    assert_eq!(arena, "records");
    let NativeConvertError::ReadRecord { id, source } = *source else {
        panic!("record context")
    };
    assert_eq!(id.as_str(), refused);
    assert!(source.is_data());
    assert!(records.next().is_none());
    assert!(namespace.arena_iter_as::<Record>("absent").next().is_none());
}

#[test]
fn typed_native_write_errors_identify_input_ordinal_without_replacing_the_arena() {
    use crate::native::{NativeConvertError, NativeNamespace};
    let good = cadmpeg_core::json!({"id": "test:native:record#first", "value": 7});
    let mut namespace = NativeNamespace::default();
    namespace
        .set_arena(
            &crate::native::test_ctx(),
            "records",
            std::slice::from_ref(&good),
        )
        .unwrap();
    let before = namespace.clone();
    let error = namespace
        .set_arena(
            &crate::native::test_ctx(),
            "records",
            &[good, cadmpeg_core::json!({"value": 8})],
        )
        .unwrap_err();
    assert!(error.to_string().contains("records"));
    assert!(error.to_string().contains("ordinal 1"));
    let NativeConvertError::Arena { arena, source } = error else {
        panic!("arena context")
    };
    assert_eq!(arena, "records");
    let NativeConvertError::WriteRecord { ordinal, source } = *source else {
        panic!("input ordinal")
    };
    assert_eq!(ordinal, 1);
    assert!(matches!(*source, NativeConvertError::MissingId));
    assert_eq!(namespace, before);

    let source_error = NativeConvertError::InvalidOwner("producer record at offset 42".into());
    let result = crate::native::arena_from(
        &crate::native::test_ctx(),
        [Err::<serde_json::Value, _>(source_error)],
    );
    assert!(
        matches!(result, Err(NativeConvertError::InvalidOwner(message)) if message == "producer record at offset 42")
    );
}

#[test]
fn native_loss_counts_carry_a_nonempty_arena_population() {
    let mut native = crate::native::Native::default();
    native
        .namespace_any_mut(crate::codec_id!("future"))
        .arenas_mut()
        .insert(cadmpeg_core::nonblank_literal!("empty"), Vec::new());
    native
        .namespace_any_mut(crate::codec_id!("future"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![NativeRecord::new(
                crate::ids::Identity::new("test:native:record#counted").expect("valid identity"),
                serde_json::Map::new(),
            )
            .unwrap()],
        );
    let counts = native.loss_counts();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].format, "future");
    assert_eq!(counts[0].kind, "records");
    assert_eq!(counts[0].count.get(), 1);
    let wire = json::to_value(&counts[0]).unwrap();
    assert_eq!(
        json::from_value::<crate::native::LossCount>(wire.clone()).unwrap(),
        counts[0]
    );
    let mut empty = wire;
    empty["count"] = cadmpeg_core::json!(0);
    assert!(json::from_value::<crate::native::LossCount>(empty).is_err());
}

#[test]
fn complete_document_refuses_duplicate_native_keys_at_every_depth() {
    let empty = json::to_string(&crate::CadIr::empty()).unwrap();
    assert_eq!(empty.matches("\"native\":{}").count(), 1);
    let document = |native: &str| empty.replace("\"native\":{}", &format!("\"native\":{native}"));
    let control = r#"{"future":{"records":[{"id":"test:native:record#first","fields":{"name":"value"}}]},"anotherfuture":{"different_records":[]}}"#;
    let wire = document(control);
    let admitted = crate::CadIr::from_json(&wire).unwrap();
    assert_eq!(
        json::to_value(&admitted).unwrap(),
        serde_json::from_str::<serde_json::Value>(&wire).unwrap(),
    );
    for (native, duplicate) in [
        (
            r#"{"future":{"records":[]},"future":{"other":[]}}"#,
            "future",
        ),
        (r#"{"future":{"records":[],"records":[]}}"#, "records"),
        (
            r#"{"future":{"records":[{"id":"test:native:record#first","id":"test:native:record#second"}]}}"#,
            "id",
        ),
        (
            r#"{"future":{"records":[{"id":"test:native:record#first","name":1,"name":2}]}}"#,
            "name",
        ),
        (
            r#"{"future":{"records":[{"id":"test:native:record#first","fields":{"name":1,"name":2}}]}}"#,
            "name",
        ),
        (
            r#"{"future":{"records":[{"id":"test:native:record#first","fields":[{"name":1,"name":2}]}]}}"#,
            "name",
        ),
    ] {
        let error = crate::CadIr::from_json(&document(native)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("duplicate key {duplicate}")),
            "{error}"
        );
    }
}

#[test]
fn deeply_nested_native_values_survive_every_stored_record_reader() {
    #[derive(Debug, PartialEq, Serialize, serde::Deserialize)]
    struct Record {
        id: String,
        nested: serde_json::Value,
    }

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth =
        cadmpeg_core::decode::u64_from_index(super::MAX_NATIVE_NESTING_DEPTH + 2);
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

    let mut nested = cadmpeg_core::json!({"value": "retained", "absent": null});
    for _ in 0..140 {
        nested = serde_json::Value::Array(vec![nested]);
    }
    let id = "test:native:record#deep";
    let fields = serde_json::Map::from_iter([("nested".to_owned(), nested.clone())]);
    let constructed = NativeRecord::new(
        crate::ids::Identity::new(id).expect("valid identity"),
        fields.clone(),
    )
    .unwrap();
    let typed = Record {
        id: id.into(),
        nested: nested.clone(),
    };
    assert_eq!(NativeRecord::from_typed(&typed).unwrap(), constructed);
    assert_eq!(constructed.to_typed::<Record>(&ctx).unwrap(), typed);

    let mut document = crate::CadIr::empty();
    document
        .native
        .namespace_any_mut(crate::codec_id!("future"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![constructed],
        );
    let wire = json::to_value(&document).unwrap();
    let admitted = json::from_value::<crate::CadIr>(wire).unwrap();
    let record = &admitted.native.namespace_any("future").unwrap().arenas()["records"][0];
    assert_eq!(record.fields().unwrap(), fields);
    assert_eq!(record.field("nested"), Some(nested));
    assert_eq!(record.field("missing"), None);
    assert_eq!(record.field("id"), None);
    assert_eq!(record.to_typed::<Record>(&ctx).unwrap(), typed);
    assert_eq!(
        json::to_string(&admitted).unwrap(),
        json::to_string(&document).unwrap()
    );
}

/// The bound belongs to the value, so it is stated where a caller-owned map
/// enters the record. Every reader of a constructed record — `Serialize`,
/// `fields`, `field`, `to_typed` and `Drop` — then descends a bounded value.
#[test]
fn a_field_nested_past_the_native_bound_never_enters_a_record() {
    use crate::native::{NativeConvertError, MAX_NATIVE_NESTING_DEPTH};

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct Record {
        id: String,
        nested: serde_json::Value,
    }

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth =
        cadmpeg_core::decode::u64_from_index(super::MAX_NATIVE_NESTING_DEPTH + 2);
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

    let id = "test:native:record#bound";
    let chain = |containers: usize| {
        let mut nested = cadmpeg_core::json!(7);
        for _ in 0..containers {
            nested = serde_json::Value::Array(vec![nested]);
        }
        nested
    };
    let record = |nested: serde_json::Value| {
        NativeRecord::new(
            crate::ids::Identity::new(id).expect("valid identity"),
            serde_json::Map::from_iter([("nested".to_owned(), nested)]),
        )
    };

    let admitted = chain(MAX_NATIVE_NESTING_DEPTH);
    assert_eq!(
        record(admitted.clone())
            .unwrap()
            .to_typed::<Record>(&ctx)
            .unwrap(),
        Record {
            id: id.to_owned(),
            nested: admitted,
        }
    );

    let refused = chain(MAX_NATIVE_NESTING_DEPTH + 1);
    let error = record(refused.clone()).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "native record {id}: field nested nests deeper than \
             {MAX_NATIVE_NESTING_DEPTH} containers"
        )
    );
    let NativeConvertError::FieldNestsTooDeep { id: offered, field } = error else {
        panic!("field context")
    };
    assert_eq!(offered.as_str(), id);
    assert_eq!(field, "nested");

    // The wire reader builds through the same constructor, so a document
    // handed in as a value tree cannot state a deeper field either.
    let wire = cadmpeg_core::json!({"id": id, "nested": refused});
    let error = json::from_value::<NativeRecord>(wire).unwrap_err();
    assert!(
        error
            .to_string()
            .contains(&format!("nests deeper than {MAX_NATIVE_NESTING_DEPTH}")),
        "{error}"
    );
}

#[test]
fn stored_text_reads_back_a_field_nested_to_the_native_bound() {
    use crate::native::MAX_NATIVE_NESTING_DEPTH;

    let id = "test:native:record#deep";
    let mut nested = cadmpeg_core::json!(7);
    for _ in 0..MAX_NATIVE_NESTING_DEPTH {
        nested = serde_json::Value::Array(vec![nested]);
    }
    let record = NativeRecord::new(
        crate::ids::Identity::new(id).unwrap(),
        serde_json::Map::from_iter([("nested".to_owned(), nested.clone())]),
    )
    .unwrap();
    assert_eq!(record.field("nested"), Some(nested.clone()));
    assert_eq!(record.fields().unwrap()["nested"], nested);
    assert_eq!(
        json::to_value(&record).unwrap(),
        cadmpeg_core::json!({"id": id, "nested": nested})
    );
}

#[test]
fn native_identity_admission_is_shared_by_all_construction_paths() {
    #[derive(Serialize)]
    struct Record<'a> {
        id: &'a str,
    }

    for id in [
        "",
        "f3d:record#1",
        "f3d:test:record#",
        "f3d:test:record#1 space",
        "f3d:test:record#1#2",
    ] {
        assert!(matches!(
            crate::ids::Identity::new(id),
            Err(crate::ids::IdentityError::InvalidId { .. })
        ));
        assert!(matches!(
            NativeRecord::from_typed(&Record { id }),
            Err(crate::native::NativeConvertError::InvalidIdentity(_))
        ));
        assert!(json::from_value::<NativeRecord>(cadmpeg_core::json!({ "id": id })).is_err());
    }

    let id = "f3d:test:record#1";
    let record = NativeRecord::new(
        crate::ids::Identity::new(id).expect("valid identity"),
        serde_json::Map::from_iter([(
            "id".to_owned(),
            serde_json::Value::String("ignored".into()),
        )]),
    )
    .unwrap();
    let typed = NativeRecord::from_typed(&Record { id }).unwrap();
    let decoded = json::from_value::<NativeRecord>(json::to_value(&record).unwrap()).unwrap();
    let admitted = NativeRecord::from_identity(crate::ids::UnknownId::mint(id).unwrap(), []);
    assert_eq!(record, admitted);
    assert_eq!(record, typed);
    assert_eq!(record, decoded);
    assert_eq!(record.id(), id);
}

/// The infallible constructor takes fields that state their own shape, so its
/// records read back through the fallible one without measurement.
#[test]
fn flat_fields_build_a_record_no_reader_has_to_measure() {
    use crate::native::NativeField;

    let id = "step:test:drawing-target#1";
    let record = NativeRecord::from_identity(
        crate::ids::Identity::new(id).unwrap(),
        [
            ("source_id".to_owned(), NativeField::Text("#42".to_owned())),
            (
                "links".to_owned(),
                NativeField::TextList(vec!["step:test:target#0".to_owned()]),
            ),
            ("id".to_owned(), NativeField::Text("ignored".to_owned())),
        ],
    );
    assert_eq!(record.id(), id);
    assert_eq!(record.field("id"), None);
    assert_eq!(record.field("source_id"), Some(cadmpeg_core::json!("#42")));
    assert_eq!(
        record.field("links"),
        Some(cadmpeg_core::json!(["step:test:target#0"]))
    );
    assert_eq!(
        NativeRecord::new(
            crate::ids::Identity::new(id).expect("valid identity"),
            record.fields().unwrap().clone()
        )
        .unwrap(),
        record,
        "the measured constructor admits what the flat one builds"
    );
}

#[test]
fn rejected_typed_identity_does_not_replace_an_existing_arena() {
    #[derive(Serialize)]
    struct Record<'a> {
        id: &'a str,
    }

    let mut namespace = crate::native::NativeNamespace::default();
    namespace
        .set_arena(
            &crate::native::test_ctx(),
            "records",
            &[Record {
                id: "f3d:test:record#1",
            }],
        )
        .unwrap();
    let before = namespace.clone();
    assert!(namespace
        .set_arena(
            &crate::native::test_ctx(),
            "records",
            &[Record { id: "invalid" }]
        )
        .is_err());
    assert_eq!(namespace, before);
}

#[test]
fn native_records_use_own_ids_for_counts_diff_and_validation() {
    let left = unit_cube().expect("valid unit cube fixture");
    let mut right = left.clone();
    right
        .native
        .namespace_any_mut(crate::codec_id!("f3d"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("act_guids"),
            vec![NativeRecord::new(
                crate::ids::Identity::new("f3d:test:act-guid#0").expect("valid identity"),
                serde_json::Map::new(),
            )
            .expect("valid native identity")],
        );
    right
        .native
        .namespace_any_mut(crate::codec_id!("sldprt"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("configurations"),
            vec![NativeRecord::new(
                crate::ids::Identity::new("sldprt:test:configuration#0").expect("valid identity"),
                serde_json::Map::new(),
            )
            .expect("valid native identity")],
        );
    right.native.finalize();

    let result = diff(&left, &right);
    assert_eq!(
        result
            .per_arena
            .iter()
            .find(|arena| arena.kind == "native.f3d.act_guids")
            .unwrap()
            .added,
        ["f3d:test:act-guid#0"]
    );
    assert_eq!(
        result
            .per_arena
            .iter()
            .find(|arena| arena.kind == "native.sldprt.configurations")
            .unwrap()
            .added,
        ["sldprt:test:configuration#0"]
    );
    crate::examples::add_document_root(&mut right);
    let report = validate_neutral(&right).expect("validate the neutral model");
    assert_eq!(report.entity_counts["native.f3d.act_guids"], 1);
    assert_eq!(report.entity_counts["native.sldprt.configurations"], 1);
    assert!(report.is_ok(), "{:?}", report.findings);

    right
        .native
        .namespace_any_mut(crate::codec_id!("sldprt"))
        .arenas_mut()
        .get_mut("configurations")
        .unwrap()[0] = NativeRecord::new(
        crate::ids::Identity::new("f3d:test:act-guid#0").expect("valid identity"),
        serde_json::Map::new(),
    )
    .expect("valid native identity");
    right.native.finalize();
    assert!(validate_neutral(&right)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == "entity id is not globally unique"));
}

/// The streaming canonical serializer must render the byte-exact text of the
/// `serde_json::to_value` route it replaced for a record of finite numbers:
/// recursively sorted object keys, `f32` widened to `f64`, and externally
/// tagged enum forms. A non-finite number, which that route wrote as `null`,
/// is refused by its path.
#[test]
fn from_typed_matches_value_tree_canonical_text() {
    #[derive(Serialize)]
    enum CanonShape {
        Unit,
        Newtype(u32),
        Tuple(i8, bool),
        Struct { zulu: f64, alpha: Option<String> },
    }

    #[derive(Serialize)]
    struct Shape<'a> {
        id: &'a str,
        #[serde(flatten)]
        fields: &'a serde_json::Map<String, serde_json::Value>,
    }

    #[derive(Serialize)]
    struct CanonRecord {
        id: String,
        zulu: f64,
        alpha: Vec<f64>,
        nested: BTreeMap<String, Vec<CanonShape>>,
        keyed: std::collections::HashMap<u32, char>,
        wide: f32,
        text: String,
        gone: Option<u8>,
        none_at_all: Option<u8>,
    }

    let record = CanonRecord {
        id: "f3d:test:canon#0-\"quotes\"-\u{1F980}".into(),
        zulu: -0.0,
        alpha: vec![f64::MIN_POSITIVE, f64::MAX, 0.1, -1.5e300, 3.0],
        nested: BTreeMap::from([(
            "b\nkey".to_owned(),
            vec![
                CanonShape::Unit,
                CanonShape::Newtype(7),
                CanonShape::Tuple(-3, true),
                CanonShape::Struct {
                    zulu: f64::MIN,
                    alpha: Some("s".into()),
                },
            ],
        )]),
        keyed: std::collections::HashMap::from([(12, 'x')]),
        wide: 0.1_f32,
        text: "line\u{0}break\ttab".into(),
        gone: Some(9),
        none_at_all: None,
    };

    // The oracle is the replaced route itself: a `Value` tree flattened
    // behind a leading string `id`.
    let serde_json::Value::Object(mut fields) = json::to_value(&record).unwrap() else {
        panic!("record serializes as an object");
    };
    let serde_json::Value::String(id) = fields.remove("id").unwrap() else {
        panic!("id serializes as a string");
    };
    fields.insert("zulu".to_owned(), cadmpeg_core::json!(0.0));
    let expected = json::to_string(&Shape {
        id: &id,
        fields: &fields,
    })
    .unwrap();

    let native = NativeRecord::from_typed(&record).unwrap();
    assert_eq!(native.id(), id);
    assert_eq!(json::to_string(&native).unwrap(), expected);
}

/// The refusal message a typed record holding a non-finite number converts to.
fn non_finite_refusal<T: Serialize>(record: &T) -> String {
    let error = crate::native::NativeNamespace::default()
        .set_arena(
            &crate::native::test_ctx(),
            "records",
            std::slice::from_ref(record),
        )
        .expect_err("a non-finite number has no native value");
    match cadmpeg_core::CodecError::from(error) {
        cadmpeg_core::CodecError::Malformed(message) => message,
        other => panic!("expected a malformed-record refusal, got {other}"),
    }
}

#[test]
fn a_nan_record_field_is_refused_by_its_path() {
    #[derive(Serialize)]
    struct Record {
        id: &'static str,
        bounds: [f64; 3],
    }

    let message = non_finite_refusal(&Record {
        id: "test:native:face#0",
        bounds: [1.0, f64::NAN, 3.0],
    });
    assert!(
        message.contains("field bounds[1] holds a non-finite number"),
        "{message}"
    );
}

#[test]
fn an_infinite_nested_record_field_is_refused_by_its_path() {
    #[derive(Serialize)]
    enum Carrier {
        Bounds { corners: Vec<[f64; 2]> },
    }

    #[derive(Serialize)]
    struct Record {
        id: &'static str,
        carrier: Carrier,
    }

    let message = non_finite_refusal(&Record {
        id: "test:native:face#0",
        carrier: Carrier::Bounds {
            corners: vec![[0.0, 0.0], [f64::INFINITY, 1.0]],
        },
    });
    assert!(
        message.contains("field carrier.Bounds.corners[1][0] holds a non-finite number"),
        "{message}"
    );
}

#[test]
fn a_non_finite_f32_record_field_is_refused_by_its_path() {
    #[derive(Serialize)]
    struct Record {
        id: &'static str,
        wide: f32,
    }

    let message = non_finite_refusal(&Record {
        id: "test:native:face#0",
        wide: f32::NEG_INFINITY,
    });
    assert!(
        message.contains("field wide holds a non-finite number"),
        "{message}"
    );
}

#[test]
fn native_arena_charged_load_preserves_values_and_error_context() {
    #[derive(Debug, serde::Deserialize)]
    struct Record {
        id: crate::ids::Identity,
        value: u32,
    }

    use crate::native::{NativeConvertError, NativeNamespace};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let records = [
        cadmpeg_core::json!({"id": "test:native:record#first", "value": 7,
            "payload": [null, true, false, 1.25, "line\nquoted\"", {"nested": [1, 2]}]}),
        cadmpeg_core::json!({"id": "test:native:record#refused", "value": "invalid"}),
    ];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut namespace = NativeNamespace::default();
    namespace.set_arena(&ctx, "records", &records).unwrap();
    assert_eq!(
        namespace
            .arena_as_for_decode::<serde_json::Value>(&ctx, "records")
            .unwrap(),
        records
    );

    let first = namespace.arenas()["records"][0]
        .to_typed::<Record>(&ctx)
        .unwrap();
    assert_eq!(first.id.as_str(), "test:native:record#first");
    assert_eq!(first.value, 7);
    let NativeConvertError::Arena { arena, source } = namespace
        .arena_as_for_decode::<Record>(&ctx, "records")
        .unwrap_err()
    else {
        panic!("arena error context");
    };
    assert_eq!(arena, "records");
    let NativeConvertError::ReadRecord { id, source } = *source else {
        panic!("record error context");
    };
    assert_eq!(id.as_str(), "test:native:record#refused");
    assert!(source.is_data());
}

#[test]
fn native_arena_index_sort_preserves_cycles_and_identity_ties() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    for suffixes in [
        ["e", "d", "c", "b", "a"],
        ["c", "a", "e", "b", "d"],
        ["c", "a", "c", "b", "a"],
        ["a", "a", "a", "a", "a"],
    ] {
        let records = suffixes.into_iter().enumerate().map(|(ordinal, suffix)| {
            Ok::<_, crate::native::NativeConvertError>(cadmpeg_core::json!({
                "id": format!("test:native:record#{suffix}"), "ordinal": ordinal,
            }))
        });
        let sorted = crate::native::arena_from(&ctx, records).unwrap();
        let mut expected = suffixes.into_iter().enumerate().collect::<Vec<_>>();
        expected.sort_by_key(|(_, suffix)| *suffix);
        for (record, (ordinal, suffix)) in sorted.iter().zip(expected) {
            assert_eq!(record.id(), format!("test:native:record#{suffix}"));
            assert_eq!(record.field("ordinal"), Some(cadmpeg_core::json!(ordinal)));
        }
    }
}

#[test]
fn native_finalization_sorts_changed_arenas_and_preserves_identity_ties() {
    let records = [("b", 1), ("a", 2), ("a", 3)]
        .map(|(suffix, ordinal)| {
            NativeRecord::from_typed(&cadmpeg_core::json!({
                "id": format!("test:native:record#{suffix}"), "ordinal": ordinal,
            }))
            .unwrap()
        })
        .to_vec();
    let mut native = super::Native(BTreeMap::from([(
        crate::codec_id!("test"),
        super::NativeNamespace {
            arenas: BTreeMap::from([(cadmpeg_core::nonblank_literal!("records"), records)]),
        },
    )]));
    native.finalize();
    let sorted = &native.0["test"].arenas["records"];
    assert_eq!(sorted[0].field("ordinal"), Some(cadmpeg_core::json!(2)));
    assert_eq!(sorted[1].field("ordinal"), Some(cadmpeg_core::json!(3)));
    assert_eq!(sorted[2].field("ordinal"), Some(cadmpeg_core::json!(1)));
}

#[test]
fn native_arena_sort_is_stable_by_identity() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let records = sort_fixture();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let sorted = crate::native::arena_from(
        &ctx,
        records
            .iter()
            .map(Ok::<_, crate::native::NativeConvertError>),
    )
    .unwrap();
    assert_eq!(sorted[0].id(), "test:native:record#first");
    assert_eq!(sorted[1].field("ordinal"), Some(cadmpeg_core::json!(1)));
    assert_eq!(sorted[2].field("ordinal"), Some(cadmpeg_core::json!(2)));
}

#[test]
fn arena_write_error_names_the_arena() {
    let error = super::NativeNamespace::default()
        .set_arena(&super::test_ctx(), "invalid", &["bad"])
        .unwrap_err();
    assert!(matches!(error, super::NativeConvertError::Arena { .. }));
}

#[test]
fn native_field_rewrite_does_not_require_serde_reconstruction() {
    use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
    use crate::topology::Face;
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::CodecError;

    struct FieldOwner;
    impl RewriteIdentities for FieldOwner {
        fn rewrite_native_value(
            ctx: &DecodeContext<'_>,
            value: &mut serde_json::Value,
            map: &mut IdentityMap<'_>,
        ) -> Result<(), CodecError> {
            Face::rewrite_native_value(ctx, value, map)
        }
        fn visit_identity_references(
            &self,
            _ctx: &DecodeContext<'_>,
            _visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
        ) -> Result<(), CodecError> {
            Ok(())
        }
        fn rewrite_identities(
            self,
            _ctx: &DecodeContext<'_>,
            _map: &mut IdentityMap<'_>,
        ) -> Result<Self, CodecError> {
            Ok(self)
        }
    }
    let record = NativeRecord::new(
        crate::ids::Identity::new("test:model:face#one").unwrap(),
        json::from_value(cadmpeg_core::json!({
            "sense": "forward",
            "shell": "test:model:shell#one",
            "name": "test:model:shell#one"
        }))
        .unwrap(),
    )
    .unwrap();
    let ctx = super::test_ctx();
    let fields = record
        .rewrite_fields::<FieldOwner, _>(&ctx, |id| {
            Ok(format!(
                "test:occurrence:{}",
                id.strip_prefix("test:model:").unwrap()
            ))
        })
        .unwrap();
    assert_eq!(
        fields["shell"],
        cadmpeg_core::json!("test:occurrence:shell#one")
    );
    assert_eq!(fields["name"], cadmpeg_core::json!("test:model:shell#one"));
    assert!(!fields.contains_key("id"));
    ctx.finish_session().unwrap();
}

#[test]
fn native_attribute_target_rewrite_preserves_every_wire_kind() {
    use crate::attributes::AttributeTarget;
    use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
    let ctx = super::test_ctx();
    for kind in [
        "body",
        "face",
        "shell",
        "loop",
        "coedge",
        "edge",
        "vertex",
        "tessellation",
        "record",
        "document",
    ] {
        let mut value = cadmpeg_core::json!({"kind": kind});
        if kind == "record" {
            value["value"] =
                cadmpeg_core::json!({"arena": "point_clouds", "id": "test:model:cloud#one"});
        } else if kind != "document" {
            value["value"] = cadmpeg_core::json!(format!("test:model:{kind}#one"));
        }
        let expected: AttributeTarget = json::from_value(value.clone()).unwrap();
        let remap = |id: &str| {
            Ok(format!(
                "test:occurrence:{}",
                id.strip_prefix("test:model:").unwrap()
            ))
        };
        let mut map = IdentityMap::new(remap);
        AttributeTarget::rewrite_native_value(&ctx, &mut value, &mut map).unwrap();
        map.finish().unwrap();
        let expected = crate::schema::rewrite::identities(&ctx, expected, remap).unwrap();
        assert_eq!(value, json::to_value(expected).unwrap());
    }
    ctx.finish_session().unwrap();
}

#[test]
fn native_field_copy_preserves_bits_and_holds_one_zero() {
    let record = NativeRecord::new(
        crate::ids::Identity::new("test:native:record#fields").unwrap(),
        json::from_value(cadmpeg_core::json!({
            "text": "retained text",
            "unsigned": u64::MAX,
            "negative_zero": -0.0,
            "nested": [{"text": "nested text"}]
        }))
        .unwrap(),
    )
    .unwrap();
    let ctx = super::test_ctx();
    let copied = record.copy_fields(&ctx).unwrap();
    assert_eq!(copied, record.fields().unwrap());
    assert_eq!(copied["unsigned"].as_u64(), Some(u64::MAX));
    assert_eq!(copied["negative_zero"].as_f64().unwrap().to_bits(), 0);
    ctx.finish_session().unwrap();
}

#[test]
fn native_field_copy_and_typed_rewrite_refuse_at_the_depth_limit() {
    use crate::ids::BodyId;
    use crate::topology::{Body, BodyKind};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    let fields = NativeRecord::new(
        crate::ids::Identity::new("test:native:record#fields").unwrap(),
        json::from_value(cadmpeg_core::json!({"nested": [{"text": "retained"}]})).unwrap(),
    )
    .unwrap();
    let body = NativeRecord::from_typed(&Body {
        unstated: None,
        id: BodyId::mint("test:model:body#one").unwrap(),
        kind: BodyKind::Solid,
        transform: None,
        name: Some("test:model:body#one".into()),
        color: None,
        visible: None,
    })
    .unwrap();
    for rewrite in [false, true] {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let error = if rewrite {
            body.rewrite_fields::<Body, _>(&ctx, |source| Ok(source.to_owned()))
                .unwrap_err()
        } else {
            fields.copy_fields(&ctx).unwrap_err()
        };
        let CodecError::ResourceLimit(limit) = CodecError::from(error) else {
            panic!("native refusal must stay outside serde");
        };
        assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        assert!(
            matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(sticky)) if sticky == limit)
        );
    }
    let rewritten = body
        .rewrite_fields::<Body, _>(&super::test_ctx(), |source| {
            Ok(format!(
                "test:occurrence:{}",
                source.strip_prefix("test:model:").unwrap()
            ))
        })
        .unwrap();
    assert_eq!(
        rewritten["name"],
        cadmpeg_core::json!("test:model:body#one")
    );
    assert!(!rewritten.contains_key("id"));
}

#[test]
fn typed_read_parses_the_stored_text_and_states_the_message_without_position() {
    use crate::native::NativeConvertError;
    #[derive(Debug, serde::Deserialize)]
    struct Record {
        id: crate::ids::Identity,
        value: u32,
    }
    let ctx = super::test_ctx();
    let read = NativeRecord::from_typed(&cadmpeg_core::json!({
        "id": "test:native:record#typed", "value": 7,
    }))
    .unwrap()
    .to_typed::<Record>(&ctx)
    .unwrap();
    assert_eq!(
        (read.id.as_str(), read.value),
        ("test:native:record#typed", 7)
    );
    let refused = cadmpeg_core::json!({"id": "test:native:record#typed", "value": "seven"});
    let error = NativeRecord::from_typed(&refused)
        .unwrap()
        .to_typed::<Record>(&ctx)
        .unwrap_err();
    let NativeConvertError::ReadRecord { id, source } = error else {
        panic!("record error context");
    };
    assert_eq!(id.as_str(), "test:native:record#typed");
    assert_eq!(
        source.to_string(),
        json::from_value::<Record>(refused).unwrap_err().to_string()
    );
    assert!(source.is_data());
}

#[test]
fn typed_read_holds_one_depth_frame_per_stored_container_level() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    let record = NativeRecord::from_typed(&cadmpeg_core::json!({
        "id": "test:native:record#nested", "value": [["]"], {"[": 1}],
    }))
    .unwrap();
    for (limit, admitted) in [(2, false), (3, true)] {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = limit;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let result = record.to_typed::<serde_json::Value>(&ctx);
        if admitted {
            assert_eq!(result.unwrap()["value"][1]["["], cadmpeg_core::json!(1));
        } else {
            let cadmpeg_core::CodecError::ResourceLimit(limit) =
                cadmpeg_core::CodecError::from(result.unwrap_err())
            else {
                panic!("depth refusal");
            };
            assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
            assert_eq!((limit.limit, limit.used), (2, 2));
        }
    }
}

#[test]
fn field_reads_report_invalid_stored_text_without_panicking() {
    use super::NativeConvertError;

    let id = crate::ids::Identity::new("test:native:record#invalid").unwrap();
    for (json, category) in [
        ("{", serde_json::error::Category::Eof),
        (
            r#"{"id":"test:native:record#invalid","value":1e999}"#,
            serde_json::error::Category::Syntax,
        ),
    ] {
        let record = NativeRecord {
            id: id.clone(),
            text: json.into(),
            depth: 1,
        };
        let NativeConvertError::ReadRecord {
            id: refused,
            source,
        } = record.fields().unwrap_err()
        else {
            panic!("invalid stored JSON must report its record identity");
        };
        assert_eq!(refused, id);
        assert_eq!(source.classify(), category);
        assert!(record.copy_fields(&super::test_ctx()).is_err());
        assert_eq!(record.field("value"), None);
    }
    for json in ["null", "[]", "1", r#""text""#] {
        let record = NativeRecord {
            id: id.clone(),
            text: json.into(),
            depth: 1,
        };
        assert!(matches!(
            record.fields(),
            Err(NativeConvertError::NonObject)
        ));
    }
}

#[test]
fn map_constructor_renders_the_same_canonical_json_as_serde() {
    #[derive(Serialize)]
    struct Record<'a> {
        id: &'a str,
        #[serde(flatten)]
        fields: &'a serde_json::Map<String, serde_json::Value>,
    }

    let fields = cadmpeg_core::json!({
        "a\"key": [null, true, false, u64::MAX, i64::MIN, -0.0, 1.25e100],
        "nested": {"z": ["line\nbreak", "quote\"", "back\\slash"], "a": {}},
        "text": "\u{0}\t\r é 🦀",
        "$serde_json::private::RawValue": "plain field text"
    });
    let fields = fields.as_object().unwrap().clone();
    let id = "test:native:record#escaped-\"é🦀";
    let mut zeroed = fields.clone();
    zeroed["a\"key"][5] = cadmpeg_core::json!(0.0);
    let expected = json::to_string(&Record {
        id,
        fields: &zeroed,
    })
    .unwrap();
    let record = NativeRecord::new(crate::ids::Identity::new(id).unwrap(), fields.clone()).unwrap();
    assert_eq!(json::to_string(&record).unwrap(), expected);
    let copied = record.fields().unwrap();
    assert_eq!(copied, fields);
    assert_eq!(copied["a\"key"][5].as_f64().unwrap().to_bits(), 0);
}

#[test]
fn stored_text_drops_only_an_unescaped_leading_id() {
    let ctx = super::test_ctx();
    for (id, json, inline) in [
        (
            "test:native:record#plain",
            r#"{"id":"test:native:record#plain","a":[1,{"b":null}]}"#,
            false,
        ),
        (
            "test:native:record#bare",
            r#"{"id":"test:native:record#bare"}"#,
            false,
        ),
        (
            "test:native:re\"cord#quoted",
            r#"{"id":"test:native:re\"cord#quoted","a":1}"#,
            true,
        ),
    ] {
        let record = NativeRecord::from_canonical_flat(&ctx, id, json.to_owned(), 3).unwrap();
        assert_eq!(record.text.starts_with(super::ID_MEMBER), inline, "{id}");
        assert_eq!(record.id(), id);
        assert_eq!(record.full_text(), json);
        assert_eq!(record.text_len(), json.len());
        assert_eq!(serde_json::to_string(&record).unwrap(), json);
        assert_eq!(record.field("id"), None);
        let fields = record.fields().unwrap();
        assert!(!fields.contains_key("id"));
        let rebuilt = NativeRecord::new(crate::ids::Identity::new(id).unwrap(), fields).unwrap();
        assert_eq!(rebuilt.full_text(), json);
        assert_eq!(rebuilt.text, record.text);
    }
}
