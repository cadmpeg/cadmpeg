// SPDX-License-Identifier: Apache-2.0

use super::{AnnotationBuilder, StreamHandle};

const ID: &str = "test:model:point#provenance";

#[test]
fn provenance_moves_an_owned_identity() {
    let stream = StreamHandle::new(crate::stream_name!("source"));
    let identity = crate::ids::Identity::new(ID).unwrap();
    let pointer = identity.as_str().as_ptr();
    let mut builder = AnnotationBuilder::new();
    builder.note(identity, &stream, 7, Some("point"));
    let (identity, provenance) = builder.annotations().provenance.first_key_value().unwrap();
    assert_eq!(identity.as_str().as_ptr(), pointer);
    assert_eq!(identity, ID);
    assert_eq!(provenance.stream(), "source");
    assert_eq!(provenance.offset, Some(7));
    assert_eq!(provenance.tag.as_deref(), Some("point"));
}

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
