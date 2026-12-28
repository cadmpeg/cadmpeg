// SPDX-License-Identifier: Apache-2.0
use super::*;

fn tokens(paths: &[&str]) -> RecordFields {
    RecordFields {
        tokens: paths.iter().map(|&path| path.into()).collect(),
        ..RecordFields::new()
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Shape {
    Line { length: f64 },
    Circle { radius: f64 },
}

#[derive(serde::Deserialize)]
struct Record {
    id: String,
    name: String,
    shape: Shape,
}

#[test]
fn repro_native_privacy_classifies_internal_enum_and_raw_text() {
    let json =
        r#"{"id":"synthetic:s:record#1","name":"line","shape":{"kind":"line","length":3.0}}"#;
    let fields = collect(20, || {
        let record: Record = serde_json::from_str(json).unwrap();
        assert_eq!(record.id, "synthetic:s:record#1");
        assert_eq!(record.name, "line");
        match record.shape {
            Shape::Line { length } => assert_eq!(length, 3.0),
            Shape::Circle { radius } => assert_eq!(radius, 3.0),
        }
        observe::<Record>(&record.id, json);
        Ok(())
    })
    .unwrap();
    assert_eq!(fields["synthetic:s:record#1"], tokens(&["/shape/kind"]));
}

#[test]
fn repro_native_privacy_limits_work_and_restores_collector() {
    let json =
        r#"{"id":"synthetic:s:record#1","name":"secret","shape":{"kind":"line","length":3.0}}"#;
    assert!(collect(0, || {
        observe::<Record>("synthetic:s:record#1", json);
        Ok(())
    })
    .is_err());
    assert!(collect(20, || {
        observe::<Record>("synthetic:s:record#1", json);
        Ok(())
    })
    .is_ok());
    assert!(collect::<()>(20, || Err(CodecError::InvalidInput("refusal".into()))).is_err());
    assert!(collect(20, || {
        observe::<Record>("synthetic:s:record#1", json);
        Ok(())
    })
    .is_ok());
}

#[derive(serde::Deserialize)]
#[serde(try_from = "SemanticWire")]
struct SemanticRecord;

#[derive(serde::Deserialize)]
struct SemanticWire {
    source_kind: String,
    kind: String,
    name: String,
}

impl TryFrom<SemanticWire> for SemanticRecord {
    type Error = &'static str;

    fn try_from(wire: SemanticWire) -> Result<Self, Self::Error> {
        if wire.source_kind != "Dimension" || wire.kind != "dimension" {
            return Err("kind disagrees with source_kind");
        }
        if wire.name.is_empty() {
            return Err("name is empty");
        }
        Ok(Self)
    }
}

#[test]
fn repro_native_privacy_preserves_custom_admission_tokens() {
    let json = r#"{"source_kind":"Dimension","kind":"dimension","name":"private-member.f3d"}"#;
    let fields = collect(20, || {
        observe::<SemanticRecord>("synthetic:s:record#1", json);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        fields["synthetic:s:record#1"],
        tokens(&["/source_kind", "/kind"])
    );
}

#[test]
fn repro_native_privacy_tells_byte_payloads_from_tokens() {
    use crate::native::bytes::NativeBytes;

    #[derive(serde::Deserialize)]
    struct Framed {
        _shape: Shape,
        _raw_bytes: NativeBytes,
        _tails: Vec<NativeBytes<[u8; 2]>>,
    }

    let json = r#"{"_shape":{"kind":"line","length":3.0},"_raw_bytes":"4b6172","_tails":["0001"]}"#;
    let fields = collect(20, || {
        observe::<Framed>("synthetic:s:record#1", json);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        fields["synthetic:s:record#1"],
        RecordFields {
            tokens: BTreeSet::from(["/_shape/kind".into()]),
            payloads: BTreeSet::from(["/_raw_bytes".into(), "/_tails/0".into()]),
            ..RecordFields::new()
        }
    );
}

#[test]
fn repro_native_privacy_classifies_records_nested_past_serde_json_default_depth() {
    #[derive(serde::Deserialize)]
    struct Deep {
        id: String,
        kind: String,
        nested: serde_json::Value,
    }
    #[derive(serde::Deserialize)]
    #[serde(try_from = "Deep")]
    struct CheckedDeep;
    impl TryFrom<Deep> for CheckedDeep {
        type Error = &'static str;
        fn try_from(deep: Deep) -> Result<Self, Self::Error> {
            let _ = (deep.id, deep.nested);
            if deep.kind != "line" {
                return Err("kind must be line");
            }
            Ok(Self)
        }
    }
    let depth = 132;
    let nested = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    let json = format!(r#"{{"id":"synthetic:s:record#1","kind":"line","nested":{nested}}}"#);
    let fields = collect(20, || {
        observe::<CheckedDeep>("synthetic:s:record#1", &json);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        fields.get("synthetic:s:record#1"),
        Some(&tokens(&["/kind"]))
    );
}

#[test]
fn repro_native_privacy_counts_second_guid_probe() {
    #[derive(serde::Deserialize)]
    struct Wire {
        source_asset: String,
    }
    #[derive(serde::Deserialize)]
    #[serde(try_from = "Wire")]
    struct GuidOnly;
    impl TryFrom<Wire> for GuidOnly {
        type Error = &'static str;
        fn try_from(wire: Wire) -> Result<Self, Self::Error> {
            if cadmpeg_core::text::is_guid_hyphenated(&wire.source_asset) {
                Ok(Self)
            } else {
                Err("expected hyphenated GUID")
            }
        }
    }
    let json = r#"{"source_asset":"11111111-2222-4333-8444-555555555555"}"#;
    assert!(collect(1, || {
        observe::<GuidOnly>("synthetic:s:record#1", json);
        Ok(())
    })
    .is_err());
    let fields = collect(2, || {
        observe::<GuidOnly>("synthetic:s:record#1", json);
        Ok(())
    })
    .unwrap();
    assert!(!fields
        .get("synthetic:s:record#1")
        .is_some_and(|record| record.tokens.contains("/source_asset")));
}
