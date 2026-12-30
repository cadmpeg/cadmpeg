// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;
use std::sync::Mutex;

use super::{normalise, sweep, Step};
use cadmpeg_core::json;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    #[serde(rename = "items")]
    _items: Vec<Branch>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Branch {
    Strict {
        #[serde(rename = "inner")]
        _inner: StrictValue,
    },
    Loose {
        #[serde(rename = "inner")]
        _inner: LooseValue,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictValue {
    #[serde(rename = "value")]
    _value: u32,
}

#[derive(Deserialize)]
struct LooseValue {
    #[serde(rename = "value")]
    _value: u32,
}

#[test]
fn equal_child_keys_under_different_parent_variants_are_both_probed() {
    for kinds in [["strict", "loose"], ["loose", "strict"]] {
        let document = json!({"items": [
            {"kind": kinds[0], "inner": {"value": 1}},
            {"kind": kinds[1], "inner": {"value": 2}},
        ]});
        let swept = sweep(
            &document,
            &json!({"items": []}),
            |probe| Document::deserialize(probe).map(drop),
            &Mutex::default(),
        )
        .expect("every path comes from the document");
        assert_eq!(
            swept.accepting.into_iter().collect::<Vec<_>>(),
            ["/items/#/inner"],
        );
        assert_eq!(swept.swept, 5);
    }
}

#[test]
fn a_graft_an_earlier_document_produced_is_not_read_again() {
    let first = json!({"items": [{"kind": "strict", "inner": {"value": 1}}]});
    let second = json!({"items": [
        {"kind": "strict", "inner": {"value": 1}},
        {"kind": "loose", "inner": {"value": 2}},
    ]});
    let reads = Cell::new(0_usize);
    let accepts = |probe: &Value| {
        reads.set(reads.get() + 1);
        Document::deserialize(probe).map(drop)
    };
    let empty = json!({"items": []});
    let fresh = sweep(&second, &empty, accepts, &Mutex::default())
        .expect("every path comes from the document");
    let fresh_reads = reads.replace(0);

    let probed = Mutex::default();
    sweep(&first, &empty, accepts, &probed).expect("every path comes from the document");
    reads.set(0);
    let shared =
        sweep(&second, &empty, accepts, &probed).expect("every path comes from the document");

    assert_eq!(shared.accepting, fresh.accepting);
    assert_eq!(
        shared.accepting.into_iter().collect::<Vec<_>>(),
        ["/items/#/inner"],
    );
    assert!(
        reads.get() < fresh_reads,
        "the strict element was read again: {} reads, {fresh_reads} without the earlier document",
        reads.get()
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NestedDocument {
    #[serde(rename = "meta")]
    _meta: Option<Meta>,
    #[serde(rename = "items")]
    _items: Vec<StrictValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Meta {
    #[serde(rename = "name")]
    _name: String,
    #[serde(rename = "extra")]
    _extra: Vec<LooseValue>,
}

#[test]
fn an_element_the_empty_document_cannot_hold_is_probed_in_its_member() {
    let document = json!({
        "meta": {"name": "a", "extra": [{"value": 1}]},
        "items": [{"value": 2}],
    });
    let swept = sweep(
        &document,
        &json!({"meta": null, "items": []}),
        |probe| NestedDocument::deserialize(probe).map(drop),
        &Mutex::default(),
    )
    .expect("every path comes from the document");
    assert_eq!(
        swept.accepting.into_iter().collect::<Vec<_>>(),
        ["/meta/extra/#"],
    );
    assert_eq!(swept.swept, 4);
    assert_eq!(swept.fallbacks, 0);
}

#[test]
fn source_member_names_cannot_alias_path_separators() {
    assert_eq!(
        normalise(&[Step::Key("a/b~c".into()), Step::Index(0)]),
        "/a~1b~0c/#",
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExistingSentinelDocument {
    #[serde(rename = "items")]
    _items: Vec<ExistingSentinelItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExistingSentinelItem {
    #[serde(rename = "value")]
    _value: u32,
    #[serde(rename = "zz_bogus")]
    _sentinel: u32,
}

#[test]
fn an_existing_sentinel_member_is_preserved_while_probing() {
    let document = json!({"items": [{"value": 1, "zz_bogus": 7}]});
    assert!(
        ExistingSentinelDocument::deserialize(&document).is_ok(),
        "the sentinel fixture must be admitted before the sweep runs"
    );
    let swept = sweep(
        &document,
        &json!({"items": []}),
        |probe| ExistingSentinelDocument::deserialize(probe).map(drop),
        &Mutex::default(),
    )
    .expect("every path comes from the document");

    assert!(
        swept.accepting.is_empty(),
        "the extra suffixed key is denied"
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceNamesDocument {
    #[serde(rename = "items")]
    _items: Vec<SourceNames>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceNames {
    #[serde(rename = "lists")]
    _lists: std::collections::BTreeMap<String, Vec<u32>>,
}

#[test]
fn an_object_that_refuses_the_key_by_name_is_read_once_and_a_map_with_each_kind_of_value() {
    let document = json!({"items": [{"lists": {"a": [1]}}]});
    let reads = Cell::new(0_usize);
    let swept = sweep(
        &document,
        &json!({"items": []}),
        |probe| {
            reads.set(reads.get() + 1);
            SourceNamesDocument::deserialize(probe).map(drop)
        },
        &Mutex::default(),
    )
    .expect("every path comes from the document");
    assert_eq!(
        swept.accepting.into_iter().collect::<Vec<_>>(),
        ["/items/#/lists"],
    );
    let unchanged_document = 1;
    let refusing_objects = 2;
    assert_eq!(
        reads.get(),
        unchanged_document + refusing_objects + super::probe_values().len()
    );
}
