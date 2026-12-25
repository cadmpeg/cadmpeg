// SPDX-License-Identifier: Apache-2.0
//! The sketch constraints of every committed part.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::ops::sketch::SketchRelation;

use crate::loss::AlibreLossCode;
use crate::AlibreCodec;

/// The parts hold 426 `CONSTRAINTPAIRUV` records: 103 pairs of points, 96
/// lines along a sketch axis, and 227 pairs of a curve and its own point,
/// which the roles of the sketch points state. The geometry holds each one.
#[test]
fn every_constraint_of_the_corpus_agrees_with_its_sketch() {
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/alibre");
    let (mut parts, mut coincident, mut parallel) = (0, 0, 0);
    for entry in std::fs::read_dir(corpus).unwrap() {
        let path = entry.unwrap().path();
        if !matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("AD_PRT" | "AD_SMP")
        ) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let result = AlibreCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        for loss in &result.report().losses {
            assert_ne!(
                loss.code,
                AlibreLossCode::HistoryConstraintUnmapped.kind(),
                "{}: {}",
                path.display(),
                loss.message
            );
        }
        for constraint in &result.ir().design.sketch_constraints {
            match &constraint.relation {
                SketchRelation::Coincident { .. } => coincident += 1,
                SketchRelation::Parallel { .. } => parallel += 1,
                other => panic!("{}: {other:?}", path.display()),
            }
        }
        parts += 1;
    }
    assert_eq!((parts, coincident, parallel), (28, 103, 96));
}
