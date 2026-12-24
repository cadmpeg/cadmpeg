// SPDX-License-Identifier: Apache-2.0

use super::{check_pcurves, untrimmed_surface_curve};
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::topology::{EdgeEnds, Sense};

const AGAINST: &str = "geometry_consistency.pcurve-interval-runs-against-coedge";

/// The rules that a use of the quarter circle breaks, where the coedge has
/// `sense` and states `range`.
fn broken_rules(sense: Sense, range: Option<[f64; 2]>, closed: bool) -> Vec<String> {
    let mut ir = untrimmed_surface_curve();
    let coedge = &mut ir.geometry.coedges[0];
    coedge.sense = sense;
    coedge.pcurves[0].parameter_range =
        range.map(|range| DirectedParameterRange::new(range).unwrap());
    if closed {
        let start = ir.geometry.edges[0].ends.as_ref().unwrap().start.clone();
        ir.geometry.edges[0].ends = Some(EdgeEnds::new(start.clone(), start));
    }
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    findings
        .into_iter()
        .map(|finding| finding.rule.as_str().to_owned())
        .collect()
}

/// The edge runs from a quarter to a half of the turn.
#[test]
fn a_stated_pcurve_interval_runs_in_the_direction_of_its_coedge() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let edge = [FRAC_PI_2, PI];
    let back = [PI, FRAC_PI_2];
    let none: [&str; 0] = [];
    assert_eq!(broken_rules(Sense::Forward, Some(edge), false), none);
    assert_eq!(broken_rules(Sense::Reversed, Some(back), false), none);
    assert_eq!(broken_rules(Sense::Reversed, Some(edge), false), [AGAINST]);
    assert_eq!(broken_rules(Sense::Forward, Some(back), false), [AGAINST]);
    for sense in [Sense::Forward, Sense::Reversed] {
        assert_eq!(broken_rules(sense, None, false), none);
        // The ends of a closed edge do not tell its direction.
        let turn = [FRAC_PI_2, FRAC_PI_2 + TAU];
        assert_eq!(broken_rules(sense, Some(turn), true), none);
    }
}
