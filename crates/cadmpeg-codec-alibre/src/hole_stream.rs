// SPDX-License-Identifier: Apache-2.0
//! The populated `HOLE_OPERATIONS_DATA` stream of a part with one through-all
//! simple hole (`alibre.md` §1.3).
//!
//! The stream is [`HEAD`], 35 little-endian `f64` values, and [`TAIL`]. The
//! values repeat the sketch plane and the diameter of the hole in `STEP_DATA`,
//! in centimetres, between constants.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::slot_mut;
use cadmpeg_core::decode::View;

use crate::frame::Vec3;
use crate::history::{End, History, Operation};
use crate::units::CM_TO_MM;

const HEAD: [u8; 41] = [
    0, 0x56, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0,
    0, 0, 2, 0, 0, 0, 0, 0, 0, 0,
];
const TAIL: [u8; 41] = [
    1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0,
];
const VALUES: usize = 35;
const HOLDS_WITHIN: f64 = 1e-12;

fn expected(history: &History) -> Option<[f64; VALUES]> {
    let mut holes = history
        .features
        .iter()
        .filter_map(|feature| match &feature.operation {
            Operation::Hole {
                sketch,
                diameter,
                head,
                end,
            } => Some((
                *sketch,
                *diameter,
                head.is_none() && *end == End::ThroughAll,
            )),
            _ => None,
        });
    let (Some((sketch, diameter, true)), None) = (holes.next(), holes.next()) else {
        return None;
    };
    let Operation::Sketch(sketch) = &history.features[sketch].operation else {
        return None;
    };
    let diameter = history.parameters[diameter].value / CM_TO_MM;
    let mut values = [0.0; VALUES];
    let mut put = |at: usize, vector: Vec3| -> Option<()> {
        slot_mut(&mut values, at, 3).ok()?.copy_from_slice(&vector);
        Some(())
    };
    put(0, [1.0, 0.0, 0.0])?;
    put(3, [0.0, 1.0, 0.0])?;
    put(6, [0.0, 0.0, 1.0])?;
    put(12, sketch.frame.origin.map(|value| value / CM_TO_MM))?;
    put(15, sketch.frame.z)?;
    put(18, sketch.frame.x)?;
    for (at, value) in [(24, -1.0), (25, diameter), (28, diameter), (34, -1.0)] {
        values[at] = value;
    }
    Some(values)
}

/// Whether the stream repeats the one hole of `history` and holds nothing
/// beyond the known form.
pub(crate) fn is_carried(mut stream: View<'_>, history: &History) -> bool {
    let Some(expected) = expected(history) else {
        return false;
    };
    stream.array() == Some(HEAD)
        && expected.into_iter().all(|expected| {
            stream.f64_le().is_some_and(|stored| {
                (stored - expected).abs() <= HOLDS_WITHIN * expected.abs().max(1.0)
            })
        })
        && stream.array() == Some(TAIL)
        && stream.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container::{AlibreContainer, HOLE_STREAM, STEP_STREAM};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    const BOX_HOLE: &[u8] = include_bytes!("../../../corpus/alibre/box_hole.AD_PRT");

    fn with_hole(check: impl FnOnce(&[u8], History)) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(BOX_HOLE, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let step = container.stream(&ctx, STEP_STREAM).unwrap();
        let part = crate::part21::parse(&ctx, step.window()).unwrap();
        let history = crate::history::read(&part).unwrap().unwrap();
        let stream = container.stream(&ctx, HOLE_STREAM).unwrap();
        check(stream.window(), history);
    }

    #[test]
    fn a_stream_that_repeats_the_hole_is_carried_and_any_other_value_is_not() {
        with_hole(|stream, history| {
            let carried = |bytes: &[u8]| is_carried(View::over_retained(bytes), &history);
            assert!(carried(stream));
            for at in 0..stream.len() {
                if (HEAD.len()..stream.len() - TAIL.len()).contains(&at) {
                    continue;
                }
                let mut other = stream.to_vec();
                other[at] ^= 0x40;
                assert!(!carried(&other), "byte {at}");
            }
            for at in 0..VALUES {
                let mut other = stream.to_vec();
                let at = HEAD.len() + 8 * at;
                other[at..at + 8].copy_from_slice(&0.125_f64.to_le_bytes());
                assert!(!carried(&other), "value at byte {at}");
            }
            assert!(!carried(&stream[..stream.len() - 1]));
            assert!(!carried(&[stream, &[0]].concat()));
        });
    }

    #[test]
    fn a_stream_of_another_hole_form_or_hole_count_is_not_carried() {
        with_hole(|stream, mut history| {
            let carried = |history: &History| is_carried(View::over_retained(stream), history);
            let at = history
                .features
                .iter()
                .position(|feature| matches!(feature.operation, Operation::Hole { .. }))
                .unwrap();
            let hole = history.features[at].clone();
            history.features.push(hole.clone());
            assert!(!carried(&history), "two holes");
            history.features.pop();
            let Operation::Hole {
                sketch, diameter, ..
            } = hole.operation
            else {
                panic!("a hole")
            };
            for (head, end) in [
                (Some((diameter, diameter)), End::ThroughAll),
                (None, End::Blind(diameter)),
            ] {
                history.features[at].operation = Operation::Hole {
                    sketch,
                    diameter,
                    head,
                    end,
                };
                assert!(!carried(&history), "{head:?} {end:?}");
            }
            history.features.remove(at);
            assert!(!carried(&history), "no hole");
        });
    }
}
