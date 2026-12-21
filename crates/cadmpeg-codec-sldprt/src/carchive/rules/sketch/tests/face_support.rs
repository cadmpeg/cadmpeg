//! The chain and body of an in-context group on a face.

use super::with_reader;
use crate::carchive::rules::sketch::face_support::chain_and_body;
use crate::test_support::carchive::{put_f64s, put_u32};

/// A compressed body that inflates to `data`.
fn compressed_body(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).expect("encode");
    let compressed = encoder.finish().expect("finish");
    let held = 24 + compressed.len();
    let mut bytes = vec![0];
    put_u32(&mut bytes, u32::try_from(held + 5).expect("a"));
    bytes.push(0);
    put_u32(&mut bytes, u32::try_from(held).expect("b"));
    bytes.extend([0; 16]);
    put_u32(&mut bytes, u32::try_from(data.len()).expect("ul"));
    put_u32(&mut bytes, u32::try_from(compressed.len()).expect("cl"));
    bytes.extend(compressed);
    bytes
}

/// A face support's chain and body: one identifier, the six f64, the words, two f64, u32 `1`,
/// the body, the closing u16 `0`, the settings' u32 `0` and `02 00 01 00`. Returns the bytes and
/// the offset of the settings.
fn face_support(words: [u32; 4]) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0xffff_fffe);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    put_f64s(&mut bytes, &[0.036, -0.0046, 0.053, 0.04, -0.0046, 0.053]);
    for word in words {
        put_u32(&mut bytes, word);
    }
    bytes.extend([0; 8]);
    put_f64s(&mut bytes, &[-0.0051, 0.0031]);
    put_u32(&mut bytes, 1);
    bytes.extend(compressed_body(b"face body"));
    let settings = bytes.len() + 2;
    bytes.extend([0; 6]);
    bytes.extend([2, 0, 1, 0]);
    (bytes, settings)
}

#[test]
fn a_face_support_reads_its_chain_and_the_face_body_up_to_the_settings() {
    let (bytes, settings) = face_support([1, 0, 1, 1]);
    with_reader(&bytes, |r| {
        assert_eq!(chain_and_body(r), Ok(Some(0)));
        assert_eq!(r.p, settings);
    });
}

#[test]
fn a_face_support_without_its_words_is_left_to_the_chains() {
    let (bytes, _) = face_support([1, 0, 2, 1]);
    with_reader(&bytes, |r| {
        assert_eq!(chain_and_body(r), Ok(None));
        assert_eq!(r.p, 0);
    });
}
