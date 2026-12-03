// SPDX-License-Identifier: Apache-2.0
use super::*;

fn record() -> Vec<u8> {
    let mut bytes = vec![0; head::LEN];
    bytes[head::PREFIX..head::INPUT_OBJECT].copy_from_slice(&head::PREFIX_VALUE);
    bytes[head::INPUT_OBJECT..head::MIDDLE].copy_from_slice(&7u16.to_le_bytes());
    bytes[head::MIDDLE..head::M_VALUE].copy_from_slice(&head::MIDDLE_VALUE);
    bytes[head::M_VALUE..head::SUFFIX].copy_from_slice(&23u32.to_le_bytes());
    bytes[head::SUFFIX..head::STATE].copy_from_slice(&head::SUFFIX_VALUE);
    bytes[head::STATE] = 4;
    bytes[head::END_WORD..].copy_from_slice(&1u32.to_le_bytes());
    bytes
}

#[test]
fn native_head_keeps_reference_m_value_and_state() {
    let mut state = [0; 18];
    state[0] = 4;
    assert_eq!(values(&record()), Some((7, 23, state)));
}

#[test]
fn truncated_or_different_heads_have_no_single_input_reading() {
    let bytes = record();
    for end in 0..bytes.len() {
        assert!(values(&bytes[..end]).is_none());
    }
    for offset in [head::PREFIX, head::MIDDLE, head::SUFFIX, head::END_WORD] {
        let mut bytes = bytes.clone();
        bytes[offset] ^= 2;
        assert!(values(&bytes).is_none());
    }
    for tag in [0x7fff_u16, 0x8001] {
        let mut bytes = record();
        bytes[head::INPUT_OBJECT..head::MIDDLE].copy_from_slice(&tag.to_le_bytes());
        assert!(values(&bytes).is_none());
    }
    let mut bytes = record();
    bytes[head::INPUT_OBJECT..head::MIDDLE].copy_from_slice(&0u16.to_le_bytes());
    let (_, m, state) = values(&record()).unwrap();
    assert_eq!(values(&bytes), Some((0, m, state)));
}

#[test]
fn the_first_matching_head_is_read_in_source_order() {
    let mut bytes = record();
    let mut second = record();
    second[head::M_VALUE..head::SUFFIX].copy_from_slice(&31u32.to_le_bytes());
    bytes.extend_from_slice(&second);
    assert_eq!(first_values(&bytes), values(&record()));
    assert_eq!(first_values(&record()), values(&record()));
}

fn document_record(path: &str) -> (Vec<u8>, Vec<crate::records::FeatureInputClass>) {
    let mut bytes = Vec::new();
    let mut classes = Vec::new();
    for name in ["moExtObject_c", "moCStringHandle_c"] {
        classes.push(crate::records::FeatureInputClass {
            id: name.into(),
            parent: "lane".into(),
            ordinal: u32::try_from(classes.len()).unwrap(),
            offset: u64::try_from(bytes.len()).unwrap(),
            name: name.into(),
        });
        bytes.extend_from_slice(&[0xff, 0xff, 1, 0]);
        bytes.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
    }
    let units = path.encode_utf16().collect::<Vec<_>>();
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff]);
    if units.len() < 255 {
        bytes.push(u8::try_from(units.len()).unwrap());
    } else {
        bytes.push(255);
        bytes.extend_from_slice(&u16::try_from(units.len()).unwrap().to_le_bytes());
    }
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    (bytes, classes)
}

#[test]
fn referenced_documents_keep_empty_short_and_extended_cstrings() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    for path in [
        String::new(),
        "corpus/sldprt/extrude_up_to_vertex_low.SLDPRT".into(),
        "p".repeat(300),
    ] {
        let (bytes, classes) = document_record(&path);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        assert_eq!(
            document_paths(&ctx, &bytes, &classes, 0, bytes.len()).unwrap(),
            (vec![path], 0)
        );
    }
}

#[test]
fn referenced_document_reads_stay_inside_the_feature() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let (bytes, classes) = document_record("corpus/sldprt/extrude_up_to_vertex_low.SLDPRT");
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    assert_eq!(
        document_paths(&ctx, &bytes, &classes, 1, bytes.len()).unwrap(),
        (vec![], 0)
    );
    assert_eq!(
        document_paths(&ctx, &bytes, &classes, 0, bytes.len() - 1).unwrap(),
        (vec![], 1)
    );
    assert_eq!(
        document_paths(&ctx, &bytes, &classes[..1], 0, bytes.len()).unwrap(),
        (vec![], 1)
    );
}
