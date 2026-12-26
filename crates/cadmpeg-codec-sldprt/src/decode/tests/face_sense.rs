// SPDX-License-Identifier: Apache-2.0
//! Stored FACE sense through B-rep decoding.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::topology::Sense;

use super::vertex_loop::two_loop_face_nodes;
use crate::test_support::container::{make_block, outer_header};
use crate::SldprtCodec;
use cadmpeg_parasolid::test_support::sequence::{sequence_of, F};

#[test]
fn node_sequence_face_sense_reaches_cadir() {
    for (marker, expected) in [
        (b'+', Sense::Forward),
        (b'-', Sense::Reversed),
        (0, Sense::Forward),
        (b'?', Sense::Forward),
    ] {
        let mut nodes = two_loop_face_nodes(true);
        nodes[3].2[8] = F::C(marker);
        let (payload, _) = sequence_of(&nodes);
        let mut file = outer_header();
        file.extend_from_slice(&make_block(0x20, "Contents/Config-0-Partition", &payload));
        let result = SldprtCodec
            .decode(&mut Cursor::new(file), &DecodeOptions::default())
            .unwrap();
        let faces = &result.ir().geometry.faces;
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].sense, expected);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "topology.face-sense-invalid"),
            !matches!(marker, b'+' | b'-')
        );
    }
}
