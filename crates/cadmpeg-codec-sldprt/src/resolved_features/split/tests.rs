use super::{identity_words, read_prefix, SurfacePrefix};

fn expected(count: u16, token: u16, class: Option<&str>) -> SurfacePrefix<'_> {
    SurfacePrefix {
        count,
        token: u32::from(token),
        class,
        identity_words: None,
    }
}

fn prefix(padding: usize) -> (Vec<u8>, usize) {
    let mut bytes = vec![0xff, 0xfe, 0xff, 0];
    let tail = bytes.len();
    bytes.extend([0; 60]);
    bytes[tail..tail + 5].copy_from_slice(&[0, 0xff, 0xff, 0, 0]);
    bytes[tail + 6..tail + 14].fill(0xff);
    bytes[tail + 54..tail + 56].copy_from_slice(&2u16.to_le_bytes());
    bytes.extend(vec![0; padding]);
    bytes.extend(3u16.to_le_bytes());
    let reference = bytes.len();
    bytes.extend(0x8001u16.to_le_bytes());
    (bytes, reference)
}

#[test]
fn reads_narrow_and_wide_surface_counts() {
    for (padding, token) in [(0, 0x8001u16), (0, u16::MAX), (4, 0x8001), (4, u16::MAX)] {
        let (mut bytes, reference) = prefix(padding);
        bytes[reference..reference + 2].copy_from_slice(&token.to_le_bytes());
        let class = "moEndFace3IntSurfIdRep_c";
        assert_eq!(
            read_prefix(&bytes, 0, bytes.len(), |at| (at == reference)
                .then_some(class)),
            Some(expected(3, token, Some(class)))
        );
    }
}

#[test]
fn a_tail_marker_that_opens_with_byte_one_frames_the_prefix() {
    for (marker, read) in [(1, true), (2, false)] {
        let (mut bytes, reference) = prefix(0);
        bytes[4] = marker;
        let class = "moEndFace3IntSurfIdRep_c";
        assert_eq!(
            read_prefix(&bytes, 0, bytes.len(), |at| (at == reference)
                .then_some(class)),
            read.then(|| expected(3, 0x8001, Some(class))),
            "{marker}"
        );
    }
}

#[test]
fn retains_unresolved_class_tokens_and_refuses_truncation() {
    let (bytes, reference) = prefix(0);
    assert!(
        read_prefix(&bytes, 0, bytes.len() - 1, |at| (at == reference)
            .then_some("moSimpleSurfIdRep_c"))
        .is_none()
    );
    assert_eq!(
        read_prefix(&bytes, 0, bytes.len(), |_| None),
        Some(expected(3, 0x8001, None))
    );
    assert!(read_prefix(&bytes, 0, bytes.len() + 1, |_| None).is_none());
}

#[test]
fn refuses_multiple_prefixes() {
    let (mut bytes, first) = prefix(0);
    let (second, relative) = prefix(4);
    let next = bytes.len() + relative;
    bytes.extend(second);
    assert!(read_prefix(&bytes, 0, bytes.len(), |at| [first, next]
        .contains(&at)
        .then_some("moSimpleSurfIdRep_c"))
    .is_none());
}

#[test]
fn retains_large_counts_and_object_reference_tokens() {
    let (mut bytes, reference) = prefix(0);
    bytes[reference - 2..reference].copy_from_slice(&4097u16.to_le_bytes());
    assert_eq!(
        read_prefix(&bytes, 0, bytes.len(), |_| None),
        Some(expected(4097, 0x8001, None))
    );
    bytes[reference - 2..reference].copy_from_slice(&3u16.to_le_bytes());
    bytes[reference..reference + 2].copy_from_slice(&7u16.to_le_bytes());
    assert_eq!(
        read_prefix(&bytes, 0, bytes.len(), |_| None),
        Some(expected(3, 7, None))
    );
    assert!(read_prefix(&bytes, 1, bytes.len(), |_| None).is_none());
}

fn identity_frame(
    class: &str,
    declared: bool,
    fr_declared: bool,
    own: &[u32],
) -> (Vec<u8>, u16, usize) {
    let mut bytes = Vec::new();
    let token = if declared { u16::MAX } else { 0x8001 };
    bytes.extend(token.to_le_bytes());
    if declared {
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(u16::try_from(class.len()).unwrap().to_le_bytes());
        bytes.extend(class.as_bytes());
    }
    let body = bytes.len();
    bytes.extend(3u16.to_le_bytes());
    let fr_token = if fr_declared { u16::MAX } else { 0x8002 };
    bytes.extend(fr_token.to_le_bytes());
    if fr_declared {
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(6u16.to_le_bytes());
        bytes.extend(b"moFR_c");
    }
    bytes.extend(7u16.to_le_bytes());
    for word in [9u32, 11].into_iter().chain(own.iter().copied()) {
        bytes.extend(word.to_le_bytes());
    }
    (bytes, token, body)
}

#[test]
fn reads_identity_words_in_new_and_repeated_class_forms() {
    for (class, own) in [
        ("moEndFace3IntSurfIdRep_c", &[13u32, 17, 19][..]),
        ("moSimpleSurfIdRep_c", &[13u32][..]),
    ] {
        for declared in [false, true] {
            for fr_declared in [false, true] {
                let (frame, _, _) = identity_frame(class, declared, fr_declared, own);
                let (mut bytes, reference) = prefix(0);
                bytes.truncate(reference);
                bytes.extend(frame);
                bytes.extend([0x55; 8]);
                let value = read_prefix(&bytes, 0, bytes.len(), |at| {
                    (at == reference).then_some(class)
                })
                .unwrap();
                let mut expected = vec![
                    3,
                    if fr_declared {
                        u32::from(u16::MAX)
                    } else {
                        0x8002
                    },
                    7,
                    9,
                    11,
                ];
                expected.extend_from_slice(own);
                assert_eq!(value.identity_words, Some(expected));
            }
        }
    }
}

#[test]
fn retains_identity_words_before_unread_fields() {
    let class = "moEndFace3IntSurfIdRep_c";
    let (mut bytes, token, body) = identity_frame(class, false, false, &[13, 17, 19]);
    let class = Some(class);
    assert_eq!(
        identity_words(&bytes[..bytes.len() - 1], 0, token, class),
        Some(vec![3, 0x8002, 7, 9, 11, 13, 17])
    );
    assert!(identity_words(&bytes, 0, token, None).is_none());
    assert!(identity_words(&bytes, 0, 7, class).is_none());
    bytes[body + 4..body + 6].copy_from_slice(&0x8003u16.to_le_bytes());
    assert_eq!(
        identity_words(&bytes, 0, token, class),
        Some(vec![3, 0x8002, 0x8003])
    );
}

#[test]
fn reads_extended_factory_and_producer_tags() {
    let class = "moEndFace3IntSurfIdRep_c";
    let mut frame = Vec::new();
    frame.extend(0x7fffu16.to_le_bytes());
    frame.extend((0x8000_0000u32 | 0x0001_1172).to_le_bytes());
    frame.extend(3u16.to_le_bytes());
    frame.extend(0x7fffu16.to_le_bytes());
    frame.extend((0x8000_0000u32 | 0x0001_1171).to_le_bytes());
    frame.extend(0x7fffu16.to_le_bytes());
    frame.extend(70_000u32.to_le_bytes());
    for word in [9u32, 11, 13, 17, 19] {
        frame.extend(word.to_le_bytes());
    }
    assert_eq!(
        identity_words(&frame, 0, 0x7fff, Some(class)),
        Some(vec![
            3,
            0x8000_0000 | 0x0001_1171,
            70_000,
            9,
            11,
            13,
            17,
            19
        ])
    );
}

#[test]
fn a_lane_without_a_prefix_keeps_the_other_lanes_values() {
    let read = || Some(expected(2, 0x8123, Some("moFaceRef_c")));
    let (values, conflicting) =
        super::merge_prefixes([("split".to_owned(), read()), ("split".to_owned(), None)]);
    let value = &values["split"];
    assert_eq!(value.count, Some(2));
    assert_eq!(value.token, Some(0x8123));
    assert_eq!(value.class, Some("moFaceRef_c"));
    assert!(conflicting.is_empty());
    let (values, conflicting) = super::merge_prefixes([("split".to_owned(), None)]);
    assert!(values.is_empty() && conflicting.is_empty());
}

#[test]
fn lanes_that_read_different_prefixes_drop_the_fields_they_disagree_on() {
    let (values, conflicting) = super::merge_prefixes([
        (
            "split".to_owned(),
            Some(expected(2, 0x8123, Some("moFaceRef_c"))),
        ),
        (
            "split".to_owned(),
            Some(expected(3, 0x8123, Some("moFaceRef_c"))),
        ),
    ]);
    let value = &values["split"];
    assert_eq!(value.count, None);
    assert_eq!(value.token, Some(0x8123));
    assert!(conflicting.contains("split"));
}
