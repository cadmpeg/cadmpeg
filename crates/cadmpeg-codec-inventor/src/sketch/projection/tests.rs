// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::CodecError;

use crate::sketch::projection::parse_link;
use crate::test_support::test_fixtures::{content_at, parse};

fn link_bytes(version: u8, curve: u32, transform: u32, edge_item: u32, kind: u16) -> Vec<u8> {
    let mut bytes = content_at(7, version, &[]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for reference in [curve, transform, edge_item] {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes
}

#[test]
fn projection_link_refuses_a_null_reference() {
    for version in [22, 28, 30] {
        let bytes = link_bytes(version, 0, 0x8000_000b, 0x8000_000d, 23);
        assert!(matches!(
            parse(&bytes, |_, source| parse_link(source, version)),
            Err(CodecError::NotImplemented(_))
        ));
    }
}
