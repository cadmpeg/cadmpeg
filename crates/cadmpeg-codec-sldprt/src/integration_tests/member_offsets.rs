// SPDX-License-Identifier: Apache-2.0
//! The source position of a retained container member.

use super::versioned_part;
use crate::SldprtCodec;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

/// A member is the whole of its stream, so its record and its provenance
/// state offset 0 at every depth.
#[test]
fn a_retained_member_starts_its_stream_at_every_depth() {
    for depth in [DecodeDepth::Container, DecodeDepth::Design] {
        let result = SldprtCodec
            .decode(
                &mut std::io::Cursor::new(versioned_part()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("decode");
        let fidelity = result.source_fidelity();
        let members = fidelity
            .retained_records()
            .iter()
            .filter(|(id, _)| id.as_str() != crate::SOURCE_IMAGE_ID)
            .collect::<Vec<_>>();
        assert!(!members.is_empty(), "{depth:?}");
        for (id, record) in members {
            assert_eq!(record.offset(), 0, "{id} at {depth:?}");
            let provenance = &fidelity.annotations.provenance[id.as_str()];
            assert_eq!(provenance.offset, Some(0), "{id} at {depth:?}");
        }
    }
}
