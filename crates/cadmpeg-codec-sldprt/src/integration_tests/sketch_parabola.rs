// SPDX-License-Identifier: Apache-2.0
//! The feature-input archive walk reads a sketch that holds a parabola.

use super::decode;

#[test]
fn sketch_parabola_archive_walk_reaches_the_end_of_the_stream() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/sldprt/Pair4/sketch_parabola.SLDPRT"
    );
    let result = decode(std::fs::read(path).expect("read the corpus file"));
    assert!(!result.report().losses.iter().any(|note| {
        note.code.namespace() == "sldprt"
            && note.code.local_code() == "feature.input-archive-walk-stopped"
    }));
}
