use super::{gif_image_end, tail_word_at};
use crate::carchive::reader::Reader;
use crate::test_support::carchive::declaration;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

fn with_reader<T>(bytes: &[u8], at: usize, read: impl FnOnce(&Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    reader.p = at;
    read(&reader)
}

#[test]
fn a_sketch_picture_tail_is_u32_zero_or_one() {
    for (word, read) in [(0_u32, true), (1, true), (2, false)] {
        let bytes = word.to_le_bytes();
        assert_eq!(
            with_reader(&bytes, 0, |r| tail_word_at(r, 0)),
            read,
            "{word}"
        );
    }
}

/// A u16, the u16 length of `image` and `image`, then the next object.
fn image_then_object(image: &[u8], stated: u16) -> (Vec<u8>, usize, usize) {
    let mut bytes = vec![0, 0];
    bytes.extend(stated.to_le_bytes());
    let at = bytes.len();
    bytes.extend(image);
    let end = bytes.len();
    bytes.extend(declaration("moNodeName_c"));
    (bytes, at, end)
}

#[test]
fn an_ink_markup_image_is_a_gif_of_its_stated_length_before_the_next_object() {
    let image = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
    let len = u16::try_from(image.len()).unwrap();
    let (bytes, at, end) = image_then_object(image, len);
    assert_eq!(with_reader(&bytes, at, gif_image_end), Some(end));
    let (bytes, at, _) = image_then_object(image, len - 1);
    assert_eq!(with_reader(&bytes, at, gif_image_end), None);
    let (bytes, at, _) = image_then_object(b"PNG89a\x01\x00\x01\x00\x00\x00\x00;", len);
    assert_eq!(with_reader(&bytes, at, gif_image_end), None);
    // The reader at the field's start, before its two u16.
    let (bytes, _, end) = image_then_object(image, len);
    assert_eq!(with_reader(&bytes, 0, gif_image_end), Some(end));
}
