// SPDX-License-Identifier: Apache-2.0
//! ZIP64 record boundaries and the choice of one end record.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::probe::SeekBytes;
use super::Zip64Records;
use crate::layout::{zip64_end, zip64_locator};

#[test]
fn a_zip64_record_must_fit_its_fixed_fields_before_the_locator() {
    use cadmpeg_test_support::bytes::{put_u32, put_u64};
    for size in [0, 43, 44] {
        let mut bytes = vec![0; size + 12 + zip64_locator::LEN];
        put_u32(&mut bytes, 0, 0x0606_4b50);
        put_u64(
            &mut bytes,
            zip64_end::RECORD_SIZE,
            cadmpeg_core::decode::u64_from_index(size),
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).expect("context");
        let end = cadmpeg_core::decode::u64_from_index(size + 12);
        let mut source = SeekBytes {
            ctx: &ctx,
            source: &mut Cursor::new(bytes),
        };
        let found = Zip64Records::new(std::collections::HashSet::from([end]))
            .find(&mut source, end, 0)
            .expect("boundary probe");
        assert_eq!(found, (size == 44).then_some(0));
        ctx.finish_session().expect("session");
    }
}
