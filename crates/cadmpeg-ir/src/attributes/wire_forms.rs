// SPDX-License-Identifier: Apache-2.0
//! Depth-bound check for attribute JSON trees.

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;

use super::AttributeJson;
use crate::bounds::MAX_DOCUMENT_DEPTH;
use crate::test_support::on_a_default_thread;

/// The document's depth bound (§2.5) bounds a JSON tree. One level past the
/// deepest nesting the reader admits is refused by that bound, and the
/// deepest reads, prints the same bytes, clones, compares, and drops on a
/// default thread.
#[test]
fn json_trees_nest_to_the_document_depth_bound_on_a_default_thread() {
    fn nested(depth: usize) -> String {
        let tree = (0..depth).fold(AttributeJson::Null, |tree, level| {
            if level % 2 == 0 {
                AttributeJson::Array(vec![tree])
            } else {
                AttributeJson::Object([("k".to_owned(), tree)].into())
            }
        });
        json::to_string(&tree).unwrap()
    }
    let read = |text: &str| {
        crate::design::read::from_str::<AttributeJson>(text, &ResourceLimits::desktop())
    };
    let past = (1..=MAX_DOCUMENT_DEPTH + 1)
        .find(|&depth| read(&nested(depth)).is_err())
        .expect("the reader refuses a depth past the document bound");
    assert!(past > 1, "a single level is refused");
    let refusal = on_a_default_thread({
        let text = nested(past);
        move || read(&text).err()
    });
    assert!(
        matches!(&refusal, Some(CodecError::Malformed(message)) if message.contains("levels of a CADIR document")),
        "depth {past}: {refusal:?}"
    );
    let deepest = nested(past - 1);
    let printed = on_a_default_thread({
        let deepest = deepest.clone();
        move || {
            let value = read(&deepest).unwrap();
            let printed = json::to_string(&value).unwrap();
            let cloned = value.clone();
            assert_eq!(cloned, value);
            drop(cloned);
            drop(value);
            printed
        }
    });
    assert_eq!(printed, deepest);
}
