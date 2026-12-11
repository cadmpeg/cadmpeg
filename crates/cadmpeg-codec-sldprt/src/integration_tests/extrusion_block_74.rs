// SPDX-License-Identifier: Apache-2.0

use crate::loss::SldprtLossCode;

use super::decode;

/// Corpus parts of `swVersion` 14000 whose extrusion block is the 74-byte
/// form: the 76-byte block without its first two zero bytes.
const PARTS: [&str; 4] = [
    "corpus/sldprt/cut_blind_default.SLDPRT",
    "corpus/sldprt/cut_blind_flip.SLDPRT",
    "corpus/sldprt/cut_two_dir_unequal.SLDPRT",
    "corpus/sldprt/extrude_two_dir_unequal.SLDPRT",
];

/// Corpus parts whose extrusion ends at a vertex.
const VERTEX_PARTS: [&str; 2] = [
    "corpus/sldprt/extrude_up_to_vertex_high.SLDPRT",
    "corpus/sldprt/extrude_up_to_vertex_low.SLDPRT",
];

/// The archive walk reads the extrusion block of each part instead of
/// stopping on it.
#[test]
fn a_74_byte_extrusion_block_does_not_stop_the_walk() {
    walks_past_the_extrusion_block(&PARTS);
}

/// The walk reads the block of an extrusion that ends at a vertex.
#[test]
fn an_up_to_vertex_extrusion_block_does_not_stop_the_walk() {
    walks_past_the_extrusion_block(&VERTEX_PARTS);
}

fn walks_past_the_extrusion_block(parts: &[&str]) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
    let code = SldprtLossCode::FeatureInputArchiveWalkStopped.kind();
    for part in parts {
        let decoded = decode(std::fs::read(format!("{root}{part}")).unwrap());
        let stopped: Vec<&str> = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .map(|loss| loss.message.as_str())
            .collect();
        assert!(
            stopped
                .iter()
                .all(|message| !message.contains("extrusion 76-byte block")),
            "{part}: {stopped:?}"
        );
    }
}
