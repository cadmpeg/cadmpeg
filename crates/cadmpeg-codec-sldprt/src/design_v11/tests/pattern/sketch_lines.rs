// SPDX-License-Identifier: Apache-2.0
//! The directions of a linear pattern whose references hold sketch lines.

use super::*;
use crate::axis_tail::AxisTail;
use crate::carchive::reader::WalkedLine;
use crate::records::FeatureInputLane;
use crate::resolved_features::profiles::ExactProfiles;

/// The sketch lines `held` in the object of `Pattern1`.
pub(super) fn exact(lane: &FeatureInputLane, held: &[[f64; 7]]) -> ExactProfiles {
    let mut exact = ExactProfiles::default();
    let name = lane.names.iter().find(|name| name.value == "Pattern1");
    if let Some(name) = name {
        let at = usize::try_from(name.offset).unwrap();
        let line = |held: &[f64; 7]| WalkedLine {
            at,
            sketch: 8,
            slot: 0,
            held: AxisTail::of(*held),
        };
        exact.insert_lines(&lane.id, held.iter().map(line).collect());
    }
    exact
}

/// Each reference gives the direction of its line, and the walked flags its
/// sense. A count of lines that is not the count of the directions gives none.
#[test]
fn the_sketch_lines_of_a_linear_pattern_give_its_directions() {
    let along_y = [0.005, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let dimensions = [("D1", "3"), ("D2", "4"), ("D3", "10"), ("D4", "20")];
    for (lines, known) in [(vec![along_y; 2], true), (vec![along_y], false)] {
        let stored = Stored {
            lines,
            reverse: Some([false, true]),
            ..Stored::default()
        };
        pattern("moLPattern_c", &dimensions, stored, |pattern, _, _| {
            let [Some(first), Some(second)] = runs(pattern) else {
                panic!("the layout has two runs");
            };
            let along = |run: &LinearRun| run.direction.resolved.map(Vector3::from);
            let up = Vector3::new(0.0, 1.0, 0.0);
            let down = Vector3::new(0.0, -1.0, 0.0);
            assert_eq!(along(first), known.then_some(up));
            assert_eq!(along(second), known.then_some(down));
            assert_eq!(second.run.sides, known.then_some(RunSides::One));
        });
    }
}
