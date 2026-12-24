// SPDX-License-Identifier: Apache-2.0
//! Legacy-entity dump tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::native::{
    CatiaLegacyEntityRun, CatiaLegacyField, CatiaLegacyTypedValue, CatiaLegacyValue, CatiaNative,
};
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_legacy_run::Run;
use crate::test_support::test_object_graph::object_graph_stream;
use crate::CatiaCodec;

/// A run with a relation, a named value of two types, and a schema program.
fn run_with_program() -> (Vec<u8>, usize) {
    let mut run = Run::new(&[]);
    run.identity(1).head("Relation", 10);
    run.identity(4)
        .text("body", "#1_ + 2")
        .text("param", "(#1_ : #In Real) : Real");
    run.value_head("Real", 11);
    run.identity(9).text("name", "Result").plain_real(3.5);
    run.value_head("Integer", 12);
    run.identity(12).text("name", "Count").plain_integer(11);
    let mut bytes = run.closed();
    let program = bytes.len() + 3;
    bytes.extend(b"\xfe\xfe\xfe");
    bytes.extend([0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    bytes.extend(b"\x4e\x11\x00\x00\x00DASSAULT-SYSTEMES\x05\x00\x00\x00CATIA");
    (bytes, program)
}

fn reload(native: &CatiaNative) -> Option<CatiaNative> {
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native
        .store(&mut namespace)
        .expect("store the native records");
    CatiaNative::load(&namespace).ok()
}

#[test]
fn native_round_trips_legacy_entity_identity_runs() {
    let (bytes, program_offset) = run_with_program();
    let native = CatiaNative::decode(&bytes);
    let [run] = native.legacy_entity_runs.as_slice() else {
        panic!("one run");
    };
    assert_eq!(
        run.identities
            .iter()
            .map(|identity| (identity.entity_id, u8::from(identity.lead)))
            .collect::<Vec<_>>(),
        [(1, 0x81), (4, 0x81), (9, 0x81), (12, 0x81)]
    );
    let program = run.schema_program.as_ref().expect("schema program");
    let program_offset = u64_from_index(program_offset);
    assert_eq!(program.byte_offset, program_offset);
    assert_eq!(program.boundary_byte_offset, program_offset + 7);
    assert_eq!(
        program.boundary,
        crate::native::CatiaLegacySchemaProgramBoundary::VendorFooter
    );
    assert_eq!(program.data, [0x81, 0x04, b'F', b'o', b'o', 0x84, 0xfe]);
    assert_eq!(program.identifiers[0].byte_offset, program_offset + 1);
    assert_eq!(program.identifiers[0].value, "Foo");
    assert_eq!(
        run.fields
            .iter()
            .map(|field| (field.entity_id, field.role.as_deref(), field.role_entry))
            .collect::<Vec<_>>(),
        [
            (4, Some("body"), None),
            (4, Some("param"), None),
            (9, Some("name"), None),
            (12, Some("name"), Some(7)),
        ]
    );
    assert_eq!(run.fields[0].payload, *b"\x01\x08#1_ + 2\xfe");
    let [relation] = run.relations.as_slice() else {
        panic!("one relation");
    };
    assert_eq!(relation.expression_offset, run.fields[0].byte_offset);
    let [result, count] = run.typed_values.as_slice() else {
        panic!("two typed values");
    };
    assert_eq!(result.name.as_deref(), Some("Result"));
    assert_eq!(
        result.value,
        Some(CatiaLegacyValue::Real {
            bits: 3.5_f64.to_bits()
        })
    );
    assert!(result.id.starts_with("catia:legacy:value#00000000-"));
    assert_eq!(count.name.as_deref(), Some("Count"));
    assert_eq!(count.value, Some(CatiaLegacyValue::Integer { value: 11 }));
    assert_eq!(reload(&native).as_ref(), Some(&native));
}

#[test]
fn native_load_refuses_a_legacy_run_that_contradicts_itself() {
    let (bytes, _) = run_with_program();
    let native = CatiaNative::decode(&bytes);
    let refused = |change: fn(&mut CatiaLegacyEntityRun)| {
        let mut changed = native.clone();
        change(&mut changed.legacy_entity_runs[0]);
        assert_ne!(changed, native);
        assert!(reload(&changed).is_none());
    };
    refused(|run| {
        let program = run.schema_program.as_mut().expect("schema program");
        program.data.pop();
    });
    refused(|run| {
        let program = run.schema_program.as_mut().expect("schema program");
        program.identifiers[0].value = "Bar".to_owned();
    });
    refused(|run| run.identities[1].entity_id = 1);
    refused(|run| run.fields[0].entity_id = 9);
    refused(|run| run.fields.swap(0, 1));
    refused(|run| run.relations[0].expression.push('1'));
    refused(|run| run.relations[0].result_type = "LENGTH".to_owned());
    refused(|run| run.typed_values[0].name = Some("Other".to_owned()));
    refused(|run| run.typed_values[0].id.push('0'));
}

#[test]
fn a_legacy_value_refuses_null_optional_keys() {
    let (bytes, _) = run_with_program();
    let native = CatiaNative::decode(&bytes);
    let run = &native.legacy_entity_runs[0];
    let typed = json::to_value(&run.typed_values[0]).expect("a typed value writes");
    for key in ["type_name", "name", "value"] {
        let mut malformed = typed.clone();
        malformed[key] = serde_json::Value::Null;
        assert!(json::from_value::<CatiaLegacyTypedValue>(malformed).is_err());
    }
    let field = json::to_value(&run.fields[0]).expect("a field writes");
    for key in ["role", "role_entry", "value"] {
        let mut malformed = field.clone();
        malformed[key] = serde_json::Value::Null;
        assert!(json::from_value::<CatiaLegacyField>(malformed).is_err());
    }
}

#[test]
fn legacy_parameters_retain_and_require_the_part_container_binding() {
    let graph = object_graph_stream();
    let mut run = Run::new(&[]);
    run.identity(1).value_head("LENGTH", 10);
    run.identity(2)
        .text("name", "Width")
        .real_value("LENGTH", 12.5);
    let run = run.closed();
    let first = memchr::memmem::find(&run, &[0xea, 1, 0, 0, 0]).expect("identity one");
    let legacy_offset = graph.len() + first;
    let stream = [graph, run].concat();
    let (bytes, stream_offset) = outer_container_catpart(&stream);

    let native = CatiaNative::decode(&bytes);
    let run = native
        .legacy_entity_runs
        .iter()
        .find(|run| run.byte_offset == stream_offset + u64_from_index(legacy_offset))
        .expect("declared-stream legacy run");
    assert_eq!(
        run.outer_container.as_ref(),
        native.object_graphs[0].outer_container.as_ref()
    );
    let expected_binding = run.outer_container.clone();
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native
        .store(&mut namespace)
        .expect("store container-bound legacy run");
    let loaded = CatiaNative::load(&namespace).expect("load container-bound legacy run");
    assert_eq!(
        loaded.legacy_entity_runs[0].outer_container,
        expected_binding
    );

    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode container-bound legacy parameter");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_LEGACY_PARAMETER_COUNT.as_str()
        ),
        1
    );
    assert_eq!(decoded.ir().design.parameters.len(), 1);
}

#[test]
fn identity_lead_wire_admits_only_defined_bytes() {
    for lead in u8::MIN..=u8::MAX {
        let wire = cadmpeg_core::json!({"byte_offset": 0, "entity_id": 1, "lead": lead});
        let identity = json::from_value::<crate::native::CatiaLegacyEntityIdentity>(wire.clone());
        assert_eq!(identity.is_ok(), matches!(lead, 0x81..=0x84 | 0xe5 | 0xfd));
        match identity {
            Ok(identity) => assert_eq!(json::to_value(identity).unwrap(), wire),
            Err(error) => assert!(error.to_string().contains("lead")),
        }
    }
    let missing = cadmpeg_core::json!({"byte_offset": 0, "entity_id": 1});
    assert!(
        json::from_value::<crate::native::CatiaLegacyEntityIdentity>(missing)
            .unwrap_err()
            .to_string()
            .contains("lead")
    );
}
