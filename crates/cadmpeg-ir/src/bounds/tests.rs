// SPDX-License-Identifier: Apache-2.0

use serde_json::Value;

use super::{read_json, text_depth, MAX_DOCUMENT_DEPTH};

fn nest(depth: usize) -> Value {
    (0..depth).fold(Value::Null, |inner, _| Value::Array(vec![inner]))
}

#[test]
fn text_depth_counts_containers_outside_strings() {
    assert_eq!(text_depth("1"), 0);
    assert_eq!(text_depth("[]"), 1);
    assert_eq!(text_depth(r#"{"a":[1,{"b":{}}]}"#), 4);
    assert_eq!(text_depth(r#"["[[{", "\"[["]"#), 1);
}

#[test]
fn a_document_reads_at_the_bound_and_is_refused_past_it() {
    let read = |depth: usize| read_json::<Value>(&nest(depth).to_string());
    assert_eq!(read(MAX_DOCUMENT_DEPTH).unwrap(), nest(MAX_DOCUMENT_DEPTH));
    let refusal = read(MAX_DOCUMENT_DEPTH + 1).unwrap_err();
    assert!(
        refusal.to_string().contains("levels of a CADIR document"),
        "{refusal}"
    );
}
