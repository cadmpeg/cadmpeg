// SPDX-License-Identifier: Apache-2.0
//! The groups of entities that features name.

use crate::carchive::reader::WalkedEntity;
use crate::test_support::carchive::{declaration, read_with_classes};
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

#[test]
fn the_walk_keeps_the_members_of_each_group() {
    let unit = |bytes: &mut Vec<u8>| {
        bytes.extend(declaration("moUnitComponent_c"));
        push_fields(bytes, "02 00 00 00 00*39 ff*16 00*20");
    };
    let mut bytes = declaration("moCompEntGroup_c");
    unit(&mut bytes);
    push_fields(&mut bytes, "u32:0 u16:1");
    bytes.extend(declaration("moCompSolidBody_c"));
    unit(&mut bytes);
    // A body without an identity.
    bytes.extend([0, 0]);
    read_with_classes(&bytes, HashMap::new(), 2, Some(16_000), |reader| {
        reader.ptr(None).unwrap();
        assert_eq!(reader.p, bytes.len());
        let body = WalkedEntity::Body(None);
        assert_eq!(reader.group_reads, [(bytes.len(), vec![body])]);
    });
}
