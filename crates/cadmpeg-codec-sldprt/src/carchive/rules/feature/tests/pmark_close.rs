//! The counted close of a mark record.

use crate::carchive::rules::feature::pmark_close::counted;
use crate::test_support::carchive::reader_over;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Eight zero bytes, the u16 count of `refs`, the back-references and four zero bytes.
fn close(refs: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend(u16::try_from(refs.len()).expect("count").to_le_bytes());
    for r in refs {
        bytes.extend(r.to_le_bytes());
    }
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xff]);
    bytes
}

fn read(bytes: &[u8]) -> (bool, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, bytes);
    let found = counted(&mut reader).expect("close").is_some();
    (found, reader.p)
}

#[test]
fn a_counted_close_reads_its_back_references() {
    let bytes = close(&[0x13d, 0x167]);
    assert_eq!(read(&bytes), (true, bytes.len() - 2));
}

#[test]
fn the_fourteen_zero_close_and_class_tags_are_not_the_counted_form() {
    assert_eq!(read(&close(&[])), (false, 0));
    assert_eq!(read(&close(&[0x8103])), (false, 0));
}
