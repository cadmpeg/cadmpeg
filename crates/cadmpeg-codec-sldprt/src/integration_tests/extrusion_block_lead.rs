// SPDX-License-Identifier: Apache-2.0

use crate::loss::SldprtLossCode;

use super::decode;

/// Corpus parts of `swVersion` 14000 whose 76-byte extrusion block starts
/// two zero bytes before the archive reader's position.
const PARTS: [&str; 4] = [
    "corpus/sldprt/cut_blind_default.SLDPRT",
    "corpus/sldprt/cut_blind_flip.SLDPRT",
    "corpus/sldprt/cut_two_dir_unequal.SLDPRT",
    "corpus/sldprt/extrude_two_dir_unequal.SLDPRT",
];

/// The archive walk reads the extrusion block of each part instead of
/// stopping on it.
#[test]
fn a_76_byte_extrusion_block_with_a_two_byte_lead_does_not_stop_the_walk() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
    let code = SldprtLossCode::FeatureInputArchiveWalkStopped.kind();
    for part in PARTS {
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
