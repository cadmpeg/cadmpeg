// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::Geometry;
use crate::sketch::{Constraint, Curve, SketchAxis};

fn refuses(end: [f64; 2]) -> bool {
    let geometry = Geometry {
        points: BTreeMap::new(),
        curves: BTreeMap::from([(
            1,
            Curve::Line {
                start: [0.0, 0.0],
                end,
            },
        )]),
    };
    let parallel = Constraint::Parallel {
        record: 0,
        line: 1,
        axis: SketchAxis::X,
    };
    geometry.refuses(&parallel).is_some()
}

#[test]
fn a_line_is_parallel_to_an_axis_by_its_angle() {
    // A short line across the axis, and a long line tilted by 1e-8 radians.
    assert!(refuses([0.0, 1.0e-5]));
    assert!(!refuses([1.0e4, 1.0e-4]));
}
