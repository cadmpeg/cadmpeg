// SPDX-License-Identifier: Apache-2.0

use super::{AnnotationBuilder, StreamHandle};

const ID: &str = "test:model:point#provenance";

#[test]
fn provenance_can_preserve_a_stream_without_an_offset() {
    use cadmpeg_core::serde_erase::json;

    let stream = StreamHandle::new(crate::stream_name!("source"));
    let mut builder = AnnotationBuilder::new();
    builder.note(ID, &stream, None, Some("record"));
    let value = json::to_value(&builder.annotations().provenance[ID]).unwrap();
    assert_eq!(
        value,
        cadmpeg_core::json!({"stream": "source", "tag": "record"})
    );
    let decoded: crate::AnnotationProvenance = json::from_value(value).unwrap();
    assert_eq!(decoded.stream(), "source");
    assert_eq!(decoded.offset, None);
    assert_eq!(decoded.tag.as_deref(), Some("record"));
    assert!(
        json::from_value::<crate::AnnotationProvenance>(cadmpeg_core::json!({
            "stream": "source", "offset": null
        }))
        .is_err()
    );
}
