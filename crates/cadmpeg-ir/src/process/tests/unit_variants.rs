// SPDX-License-Identifier: Apache-2.0
//! Every unit variant of a process enum tagged by `kind` with content under
//! `value` has one spelling: `{"kind": name}`. The sweep finds each such enum
//! in the process module's source and reads every one of its unit variants.

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;
use std::path::Path;

use cadmpeg_core::json;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::process::cycle::CycleKind;
use crate::process::groups::{GroupKind, ProcessDefinition};
use crate::process::limits::{AxialFrom, HeightFrom, RadiusFrom};
use crate::process::operation::{GeometryRole, OperationClass};
use crate::process::settings::{PlungeKind, RetractPolicy};
use crate::process::setup::{JobKind, NcFunction, WorkOffset};
use crate::process::stock::{WcsOrientation, WcsOrigin};
use crate::process::technology::{Compensation, Coolant, CutMode, FeedRole, JetCut, RestSource};
use crate::process::toolpath::Motion;
use crate::test_support::round_trip::read_desktop;
use crate::test_support::sweep::{adjacent_unit_variants, rust_files};

type Reader = fn(&str) -> Result<Value, String>;

/// Reads `text` as a `T` and writes it back.
fn reads<T: Serialize + DeserializeOwned>(text: &str) -> Result<Value, String> {
    let read: T = read_desktop(text).map_err(|error| error.to_string())?;
    json::to_value(read).map_err(|error| error.to_string())
}

/// The reader of each adjacently tagged process enum with a unit variant, by
/// the enum's name.
fn readers() -> BTreeMap<&'static str, Reader> {
    let readers: [(&'static str, Reader); 22] = [
        ("AxialFrom", reads::<AxialFrom>),
        ("Compensation", reads::<Compensation>),
        ("Coolant", reads::<Coolant>),
        ("CutMode", reads::<CutMode>),
        ("CycleKind", reads::<CycleKind>),
        ("FeedRole", reads::<FeedRole>),
        ("GeometryRole", reads::<GeometryRole>),
        ("GroupKind", reads::<GroupKind>),
        ("HeightFrom", reads::<HeightFrom>),
        ("JetCut", reads::<JetCut>),
        ("JobKind", reads::<JobKind>),
        ("Motion", reads::<Motion>),
        ("NcFunction", reads::<NcFunction>),
        ("OperationClass", reads::<OperationClass>),
        ("PlungeKind", reads::<PlungeKind>),
        ("ProcessDefinition", reads::<ProcessDefinition>),
        ("RadiusFrom", reads::<RadiusFrom>),
        ("RestSource", reads::<RestSource>),
        ("RetractPolicy", reads::<RetractPolicy>),
        ("WcsOrientation", reads::<WcsOrientation>),
        ("WcsOrigin", reads::<WcsOrigin>),
        ("WorkOffset", reads::<WorkOffset>),
    ];
    BTreeMap::from(readers)
}

#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/process");
    let mut files = Vec::new();
    rust_files(&root, &["tests"], &mut files);
    let found = adjacent_unit_variants(&files);
    let readers = readers();
    assert_eq!(
        found.keys().map(String::as_str).collect::<Vec<_>>(),
        readers.keys().copied().collect::<Vec<_>>(),
        "every adjacently tagged process enum with a unit variant has a reader here"
    );
    for (name, variants) in &found {
        let read = readers[name.as_str()];
        for variant in variants {
            let bare = json!({"kind": variant});
            assert_eq!(
                read(&bare.to_string()).as_ref(),
                Ok(&bare),
                "{name}::{variant}"
            );
            for stated in [
                Value::Null,
                json!({}),
                json!([]),
                json!(0),
                json!(false),
                json!(""),
            ] {
                for text in [
                    format!(r#"{{"kind": "{variant}", "value": {stated}}}"#),
                    format!(r#"{{"value": {stated}, "kind": "{variant}"}}"#),
                ] {
                    let error =
                        read(&text).expect_err(&format!("{name}::{variant} as {text} is refused"));
                    assert!(
                        error.contains("does not state value"),
                        "{name}::{variant}: {error}"
                    );
                }
            }
        }
    }
}
