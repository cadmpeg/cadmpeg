// SPDX-License-Identifier: Apache-2.0
//! The helper point records of two full circles leave the sketch, and the
//! circles state their geometry.

use super::decode;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};

#[test]
fn two_concentric_circles_keep_their_centre_and_drop_the_points_they_run_through() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/sldprt/Pair3/sketch_concentric_ring.SLDPRT"
    );
    let result = decode(std::fs::read(path).expect("read the corpus file"));
    let design = &result.ir().design;
    let [sketch] = design.sketches.as_slice() else {
        panic!("one sketch");
    };
    let mut kinds = design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Point(_)) => "point",
            EntityDefinition::Free(PlanarCurve::Circle { .. }) => "circle",
            _ => "other",
        })
        .collect::<Vec<_>>();
    kinds.sort_unstable();
    assert_eq!(kinds, ["circle", "circle", "point"]);
    assert!(result.report().losses.iter().any(|note| {
        note.code.namespace() == "sldprt"
            && note.code.local_code() == "design.sketch-helper-left-out"
    }));
}
