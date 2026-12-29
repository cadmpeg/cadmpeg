// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the profile curves of the extrudes of a part.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::scalar::FinitePoint2;

use crate::test_support::decode_prt;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

#[test]
fn ctc_03_extrudes_name_the_closed_curves_of_their_profiles() {
    let result = decode_prt(CTC_03.to_vec());
    let design = &result.ir().design;
    let mut picked = Vec::new();
    for feature in &design.features {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            continue;
        };
        let Picks::Named(picks) = &extrude.profile.picks else {
            panic!("a named profile");
        };
        if let [pick] = picks.as_slice() {
            if matches!(pick.target, PickTarget::Sketch(_)) {
                picked.push(None);
                continue;
            }
        }
        let curves = picks
            .as_slice()
            .iter()
            .map(|pick| {
                let PickTarget::SketchEntity(id) = &pick.target else {
                    panic!("a sketch or its curves: {pick:?}");
                };
                let entity = design
                    .sketch_entities
                    .iter()
                    .find(|entity| entity.id == *id);
                match &entity.expect("a curve of the design").definition {
                    EntityDefinition::Free(curve) => curve,
                    other @ EntityDefinition::Defined { .. } => {
                        panic!("a free curve: {other:?}")
                    }
                }
            })
            .collect::<Vec<_>>();
        assert!(closed(&curves), "{:?}", feature.id);
        picked.push(Some(curves.len()));
    }
    picked.sort();
    // The first uses every curve of its sketch, the others a part of them.
    assert_eq!(
        picked,
        [
            None,
            Some(1),
            Some(4),
            Some(10),
            Some(12),
            Some(14),
            Some(16),
            Some(20),
            Some(32)
        ]
    );
}

/// Whether each end of each line of `curves` lies on another of them.
fn closed(curves: &[&PlanarCurve]) -> bool {
    /// The part states some ends in four bytes.
    const TOLERANCE: f64 = 5e-3;
    let distance = |a: &FinitePoint2, b: &FinitePoint2| {
        let (a, b) = (a.get(), b.get());
        (a.u - b.u).hypot(a.v - b.v)
    };
    curves.iter().enumerate().all(|(at, curve)| {
        let PlanarCurve::Line { start, end } = curve else {
            return true;
        };
        [start, end].into_iter().all(|place| {
            curves.iter().enumerate().any(|(other, curve)| {
                other != at
                    && match curve {
                        PlanarCurve::Line { start, end } => {
                            distance(place, start).min(distance(place, end)) < TOLERANCE
                        }
                        PlanarCurve::Arc { center, radius, .. }
                        | PlanarCurve::Circle { center, radius } => {
                            (distance(place, center) - radius.get()).abs() < TOLERANCE
                        }
                        _ => false,
                    }
            })
        })
    })
}
