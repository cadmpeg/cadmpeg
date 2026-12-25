//! The sketch tail's handling of a compressed body above the expansion allowance.

use crate::carchive::reader::Stop;
use crate::carchive::rules::sketch::region_tail;
use crate::test_support::carchive::put_u32;
use crate::test_support::carchive::read_with;

/// The u16 word of a pointer to the second region list that refers to the
/// object of index `1`.
fn region_pointer() -> Vec<u8> {
    1_u16.to_le_bytes().to_vec()
}

/// Reads the tail of `bytes` and returns the outcome, the position the read
/// stops at and the assumptions it charged.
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
    // A compressed body whose declared size is above the expansion allowance:
    // u8 `0`, u32 `a`, u8 `0`, u32 `B`, sixteen bytes, the two lengths and the
    // compressed bytes.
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
