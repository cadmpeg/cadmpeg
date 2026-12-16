use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::favhandle;
use crate::carchive::reader::Reader;

/// A favourite handle with empty strings and a flag word with bit 7 set, led by `lead` zero bytes.
fn flagged_handle(lead: usize) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut bytes = vec![0; 206];
    for _ in 0..4 {
        bytes.extend(empty);
    }
    bytes.extend([0; 92]);
    for _ in 0..2 {
        bytes.extend(empty);
    }
    bytes.extend([0; 12]);
    bytes.extend(empty);
    bytes.extend([0; 40]);
    bytes.extend(empty);
    bytes.extend(vec![0; lead]);
    bytes.extend(0x0038_0086_u32.to_le_bytes());
    bytes.extend([0; 50 + 52]);
    bytes.extend(empty);
    bytes.extend([0; 18]);
    bytes
}

#[test]
fn a_flag_word_with_bit_seven_ends_after_its_string_with_and_without_the_zero_lead() {
    for (version, lead) in [(19000, 0), (20000, 0), (20000, 4)] {
        let bytes = flagged_handle(lead);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(version));

        favhandle(&mut reader).unwrap();

        assert_eq!(reader.p, bytes.len(), "version {version}, lead {lead}");
    }
}
