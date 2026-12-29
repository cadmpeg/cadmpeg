//! The sketch tail's handling of a compressed body above the expansion allowance.

use crate::carchive::reader::Stop;
use crate::carchive::rules::sketch::region_tail;
use crate::test_support::carchive::put_u32;
use crate::test_support::carchive::read_with;

fn region_pointer() -> Vec<u8> {
    1_u16.to_le_bytes().to_vec()
}

fn read_tail(bytes: &[u8]) -> (Result<(), Stop>, usize, Vec<String>) {
    read_with(bytes, None, |reader| {
        let outcome = region_tail(reader).map(|_| ());
        (outcome, reader.p, reader.layout_assumptions.clone())
    })
}

#[test]
fn a_sketch_tail_body_above_the_expansion_allowance_is_not_read_again() {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"x").expect("encode");
    let compressed = encoder.finish().expect("finish");
    let held = 24_usize.checked_add(compressed.len()).expect("length");
    let mut bytes = region_pointer();
    put_u32(&mut bytes, 3);
    bytes.push(0);
    put_u32(
        &mut bytes,
        u32::try_from(held.checked_add(5).expect("length")).expect("a fits u32"),
    );
    bytes.push(0);
    put_u32(&mut bytes, u32::try_from(held).expect("b fits u32"));
    bytes.extend_from_slice(&[0; 16]);
    put_u32(&mut bytes, 3_000_000_000);
    put_u32(
        &mut bytes,
        u32::try_from(compressed.len()).expect("cl fits u32"),
    );
    bytes.extend_from_slice(&compressed);
    let (outcome, _, assumptions) = read_tail(&bytes);
    assert!(matches!(&outcome, Err(Stop::Refused(_))), "{outcome:?}");
    assert!(assumptions.is_empty(), "{assumptions:?}");
}

/// The words of the dimension handle after the sketch object that it holds can end with i32 `-1`
/// and u32 `0`.
#[test]
fn a_sketch_object_in_a_relation_ends_before_the_words_of_its_handle() {
    let end = |words: &[i32]| {
        let mut bytes = vec![0; 40];
        for word in words.iter().chain(&[-12345; 3]) {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 64]);
        crate::test_support::carchive::read_with_classes(
            &bytes,
            std::collections::HashMap::new(),
            1,
            Some(12_000),
            |reader| {
                reader.open.push(("moRelDimension_c".into(), 0));
                crate::carchive::rules::sketch::sktail(reader).map(|_| reader.p)
            },
        )
    };
    assert_eq!(end(&[1, 0, 0, 0x65, 0, 0]).ok(), Some(0));
    assert_eq!(end(&[1, 0, 0, 0x65, 0, -1, 0]).ok(), Some(0));
    assert!(end(&[1, 0, -1, 0x65, 0, 0]).is_err());
}
