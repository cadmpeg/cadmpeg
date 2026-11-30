// SPDX-License-Identifier: Apache-2.0
//! The curves a whole-sketch profile walks: every curve of the sketch that
//! is no construction (cadir-v11.md §6 "Sources", §6.1 "Flags": construction
//! marks geometry that no profile uses), and the region pick that names the
//! same curves.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::selection::{BoundaryUse, Members, PickTarget, Picks, SketchRegion};

use super::super::sketch::{entity_id, point2, sketch_id};
use super::super::{loss, write};
use super::{
    blind, kinds, sketch_and_extrude, sketch_and_extrude_of, square, EVALUATION_MISSING, EXTRUDE,
};

#[test]
fn a_region_pick_is_written_where_it_is_the_region_of_the_sketch() {
    let picking = |lines: &[&str]| {
        let mut ir = sketch_and_extrude(blind(), false);
        let extrude = ir
            .design
            .features
            .iter_mut()
            .find_map(|feature| match &mut feature.definition.operation {
                FeatureOperation::Extrude(extrude) => Some(extrude),
                _ => None,
            })
            .expect("the extrude");
        let Picks::Named(members) = &extrude.profile.picks else {
            panic!("a named profile");
        };
        let mut pick = members.as_slice()[0].clone();
        pick.target = PickTarget::SketchRegion {
            sketch: sketch_id("profile"),
            region: SketchRegion {
                outer: lines
                    .iter()
                    .map(|line| BoundaryUse {
                        entity: entity_id("profile", line),
                        fragment: None,
                    })
                    .collect(),
                holes: Vec::new(),
            },
        };
        extrude.profile.picks = Picks::Named(Members::new(vec![pick]).expect("one pick"));
        ir
    };
    let (report, decoded) = write(&picking(&["l1", "l2", "l3", "l4"]));
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let (report, decoded) = write(&picking(&["l1", "l2", "l3"]));
    assert!(!kinds(&decoded).contains(&"extrude"));
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(
        missing.contains(EXTRUDE) && missing.contains("a part of its sketch's regions"),
        "{missing}"
    );
}

/// A diagonal across the square closes no ring once it is construction, and
/// the square is written as the extrude; the same diagonal as profile
/// geometry keeps the Base Feature.
#[test]
fn a_whole_sketch_pick_walks_no_construction_curve() {
    let with_diagonal = |construction| {
        let mut sketch = square();
        sketch.entity(
            "diagonal",
            PlanarCurve::Line {
                start: point2(0.0, 0.0),
                end: point2(10.0, 10.0),
            },
            &[],
        );
        let mut ir = sketch_and_extrude_of(sketch, blind(), false);
        ir.design
            .sketch_entities
            .iter_mut()
            .find(|entity| entity.id == entity_id("profile", "diagonal"))
            .expect("the diagonal")
            .construction = construction;
        ir
    };
    let (report, decoded) = write(&with_diagonal(Some(true)));
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let (report, decoded) = write(&with_diagonal(None));
    assert_eq!(kinds(&decoded), ["sketch", "base"], "{:#?}", report.losses);
}
