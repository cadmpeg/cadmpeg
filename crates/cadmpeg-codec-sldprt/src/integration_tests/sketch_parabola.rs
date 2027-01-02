// SPDX-License-Identifier: Apache-2.0
//! The feature-input archive walk reads a sketch that holds a parabola.

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::FiniteReal;

use super::decode;

const EPS_LENGTH: f64 = 1e-6;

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

#[test]
fn the_parabola_of_a_sketch_is_stated_between_its_ends() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/sldprt/Pair4/sketch_parabola.SLDPRT"
    );
    let result = decode(std::fs::read(path).expect("read the corpus file"));
    let entities = &result.ir().design.sketch_entities;
    let mut parabolas =
        entities
            .iter()
            .filter_map(|entity| match entity.definition.solved_curve()? {
                PlanarCurve::Parabola {
                    focal,
                    range: Some(range),
                    ..
                } => Some((focal.get(), range.map(FiniteReal::get))),
                _ => None,
            });
    let (focal, [start, end]) = parabolas.next().expect("the parabola of the sketch");
    assert_eq!(parabolas.next(), None);
    // The ends lie at the height of the focus, twice the focal length off the axis.
    assert!((focal - 5.0).abs() < EPS_LENGTH);
    assert!((start + 10.0).abs() < EPS_LENGTH && (end - 10.0).abs() < EPS_LENGTH);
}
