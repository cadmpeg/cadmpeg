// SPDX-License-Identifier: Apache-2.0
//! The region a profile selects among the regions of its sketch
//! (cadir-v11.md §6, "Sources" and "Loops"; §6.1, "Profiles and regions").

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::write::MissingStateForm;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, PlanarCurve, SketchLoop};
use cadmpeg_ir::design::options::LoopNesting;
use cadmpeg_ir::design::selection::{
    BoundaryUse, Fragment, Members, PickTarget, Picked, Picks, SketchRegion,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::UnitVector2;

use super::super::sketch::{entity_id, point2, sketch_id, Source};
use super::super::{loss, write, write_bytes_as, EXTRUDE};
use super::history::with_a_rolled_back_extrude;
use super::{blind, kinds, sketch_and_extrude_of, square, EVALUATION_MISSING, NESTED_MEET, SIDE};

const LINES: [&str; 4] = ["l1", "l2", "l3", "l4"];
const SEVERAL: &str = "its profile has several regions";

fn circle(center: (f64, f64), radius: f64) -> PlanarCurve {
    PlanarCurve::Circle {
        center: point2(center.0, center.1),
        radius: PositiveLength::new(radius).expect("a radius"),
    }
}

/// [`square`] and a circle apart from it.
fn two_regions() -> Source {
    let mut sketch = square();
    sketch.entity("apart", circle((3.0 * SIDE, 0.0), SIDE / 2.0), &[]);
    sketch
}

/// [`square`] and a line across its middle, from the middle of `l1` to the
/// middle of `l3`.
fn divided() -> Source {
    let mut sketch = square();
    sketch.entity(
        "divider",
        PlanarCurve::Line {
            start: point2(SIDE / 2.0, 0.0),
            end: point2(SIDE / 2.0, SIDE),
        },
        &[],
    );
    sketch
}

fn boundary(uses: &[(&str, Option<(u32, u32)>)]) -> Vec<BoundaryUse> {
    uses.iter()
        .map(|(name, piece)| BoundaryUse {
            fragment: piece.map(|(index, count)| Fragment::of(index, count)),
            ..BoundaryUse::whole(entity_id("profile", name))
        })
        .collect()
}

fn region(uses: &[(&str, Option<(u32, u32)>)]) -> PickTarget {
    PickTarget::SketchRegion {
        sketch: sketch_id("profile"),
        region: SketchRegion {
            outer: boundary(uses),
            holes: Vec::new(),
        },
    }
}

fn whole_lines() -> Vec<(&'static str, Option<(u32, u32)>)> {
    LINES.iter().map(|line| (*line, None)).collect()
}

fn entities(names: &[&str]) -> Vec<PickTarget> {
    names
        .iter()
        .map(|name| PickTarget::SketchEntity(entity_id("profile", name)))
        .collect()
}

fn picks(targets: Vec<PickTarget>) -> Picks<cadmpeg_ir::design::selection::Ordered> {
    Picks::Named(
        Members::new(
            targets
                .into_iter()
                .map(|target| Picked {
                    target,
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                    resolution: None,
                })
                .collect(),
        )
        .expect("distinct picks"),
    )
}

/// Lets each extrude of `ir` pick `targets`.
fn select(ir: &mut CadIr, targets: &[PickTarget]) {
    for feature in &mut ir.design.features {
        if let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation {
            extrude.profile.picks = picks(targets.to_vec());
        }
    }
}

fn selecting(sketch: Source, targets: &[PickTarget]) -> CadIr {
    let mut ir = sketch_and_extrude_of(sketch, blind(), false);
    select(&mut ir, targets);
    ir
}

/// The number of curves of the loops of the profile of each decoded
/// extrude: exterior, then holes.
fn decoded_loops(decoded: &CadIr) -> Vec<Vec<Vec<usize>>> {
    decoded
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => Some(&extrude.profile.picks),
            _ => None,
        })
        .map(|picks| {
            let Picks::Named(members) = picks else {
                panic!("a named profile: {picks:?}");
            };
            members
                .as_slice()
                .iter()
                .map(|pick| {
                    let PickTarget::SketchRegion { region, .. } = &pick.target else {
                        panic!("a region: {pick:?}");
                    };
                    std::iter::once(&region.outer)
                        .chain(&region.holes)
                        .map(Vec::len)
                        .collect()
                })
                .collect()
        })
        .collect()
}

/// Asserts that the design writes the extrude with the square as its
/// profile.
fn writes_the_square(ir: &CadIr) {
    let (report, decoded) = write(ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    assert_eq!(decoded_loops(&decoded), [vec![vec![4]]]);
}

/// Asserts that the design charges the extrude with `reason`.
fn charges(ir: &CadIr, reason: &str) {
    let (report, decoded) = write(ir);
    assert!(!kinds(&decoded).contains(&"extrude"));
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(
        missing.contains(EXTRUDE) && missing.contains(reason),
        "{missing}"
    );
}

#[test]
fn one_region_of_two_is_written_as_that_region() {
    writes_the_square(&selecting(two_regions(), &[region(&whole_lines())]));
    writes_the_square(&selecting(two_regions(), &entities(&LINES)));
}

#[test]
fn every_level_writes_a_single_face_but_not_a_nested_disc() {
    let every = |sketch| {
        let mut ir = selecting(sketch, &[PickTarget::Sketch(sketch_id("profile"))]);
        for feature in &mut ir.design.features {
            if let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation {
                extrude.loops = Some(LoopNesting::EveryLevel);
            }
        }
        ir
    };
    writes_the_square(&every(square()));
    let mut nested = square();
    nested.entity("hole", circle((SIDE / 2.0, SIDE / 2.0), SIDE / 4.0), &[]);
    charges(
        &every(nested),
        "the profile's loop nesting is not established as alternating",
    );
}

#[test]
fn a_loop_index_selects_one_region_of_two() {
    let mut ir = selecting(
        two_regions(),
        &[PickTarget::SketchLoopRegion {
            sketch: sketch_id("profile"),
            outer: 1,
            holes: vec![],
        }],
    );
    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|s| s.id == sketch_id("profile"))
        .unwrap();
    sketch.loops = vec![
        SketchLoop::Boundary(boundary(&[("apart", None)])),
        SketchLoop::Boundary(boundary(&whole_lines())),
    ];
    writes_the_square(&ir);
}

#[test]
fn a_sketch_of_two_regions_is_not_written_as_one() {
    charges(
        &selecting(two_regions(), &[PickTarget::Sketch(sketch_id("profile"))]),
        SEVERAL,
    );
    charges(
        &selecting(
            two_regions(),
            &[region(&whole_lines()), region(&[("apart", None)])],
        ),
        SEVERAL,
    );
}

#[test]
fn a_region_of_pieces_is_charged() {
    charges(
        &selecting(
            divided(),
            &[region(&[
                ("l1", Some((0, 2))),
                ("divider", None),
                ("l3", Some((1, 2))),
                ("l4", None),
            ])],
        ),
        "its profile holds a piece of a sketch curve",
    );
}

#[test]
fn a_region_that_other_curves_divide_is_charged() {
    for targets in [vec![region(&whole_lines())], entities(&LINES)] {
        charges(
            &selecting(divided(), &targets),
            "other curves of its sketch divide its profile",
        );
    }
}

#[test]
fn a_picked_loop_is_no_hole_of_the_region_it_stands_in() {
    // A circle in the square is a hole of the sketch's region and the whole
    // of a picked region.
    let mut sketch = square();
    sketch.entity("inner", circle((SIDE / 2.0, SIDE / 2.0), 1.0), &[]);
    charges(
        &selecting(sketch, &[region(&whole_lines())]),
        "other curves of its sketch divide its profile",
    );
}

#[test]
fn a_rolled_back_extrude_holds_its_picked_region_only() {
    let rolled_back = |target: PickTarget| {
        let (mut ir, second) = with_a_rolled_back_extrude();
        let mut apart = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == entity_id("profile", "l1"))
            .expect("a line of the square")
            .clone();
        apart.id = entity_id("profile", "apart");
        apart.definition = EntityDefinition::Free(circle((3.0 * SIDE, 0.0), SIDE / 2.0));
        ir.design.sketch_entities.push(apart);
        select(&mut ir, &[region(&whole_lines())]);
        for feature in &mut ir.design.features {
            match &mut feature.definition.operation {
                FeatureOperation::Extrude(extrude) if feature.id == second => {
                    extrude.profile.picks = picks(vec![target.clone()]);
                }
                _ => {}
            }
        }
        write_bytes_as(&ir, MissingStateForm::HistoryTrue)
    };
    let (_, decoded, _) = rolled_back(region(&whole_lines()));
    assert_eq!(decoded_loops(&decoded), [vec![vec![4]], vec![vec![4]]]);
    let (report, decoded, _) = rolled_back(PickTarget::Sketch(sketch_id("profile")));
    assert_eq!(decoded_loops(&decoded), [vec![vec![4]]]);
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(missing.contains(SEVERAL), "{missing}");
}

fn line(start: (f64, f64), end: (f64, f64)) -> PlanarCurve {
    PlanarCurve::Line {
        start: point2(start.0, start.1),
        end: point2(end.0, end.1),
    }
}

/// A parabola about `center` that `regions` does not read.
fn parabola(center: (f64, f64)) -> PlanarCurve {
    PlanarCurve::Parabola {
        vertex: point2(center.0, center.1),
        axis: UnitVector2::new([1.0, 0.0]).expect("a direction"),
        focal: PositiveLength::new(0.1 * SIDE).expect("a focal length"),
        range: None,
    }
}

/// An ellipse about `center` within a tenth of the square's side.
fn ellipse(center: (f64, f64)) -> PlanarCurve {
    PlanarCurve::Ellipse {
        center: point2(center.0, center.1),
        major: UnitVector2::new([1.0, 0.0]).expect("a direction"),
        radii: [0.1, 0.05].map(|size| PositiveLength::new(size * SIDE).expect("a radius")),
        range: None,
    }
}

#[test]
fn a_picked_region_is_written_whatever_curve_its_sketch_does_not_write() {
    const UNREAD: &str = "the sketch holds a curve that is not a line, arc, circle, or ellipse";
    let whole = [PickTarget::Sketch(sketch_id("profile"))];
    // An unread curve beside the square and inside it.
    for center in [(3.0 * SIDE, 0.0), (SIDE / 2.0, SIDE / 2.0)] {
        let drawn = || {
            let mut sketch = square();
            sketch.entity("parabola", parabola(center), &[]);
            sketch
        };
        writes_the_square(&selecting(drawn(), &[region(&whole_lines())]));
        writes_the_square(&selecting(drawn(), &entities(&LINES)));
        charges(&selecting(drawn(), &whole), UNREAD);
    }
    // An ellipse is not written by F3D, so a picked region beside it writes the
    // square while one inside it is divided, as for a circle.
    let beside = || {
        let mut sketch = square();
        sketch.entity("ellipse", ellipse((3.0 * SIDE, 0.0)), &[]);
        sketch
    };
    writes_the_square(&selecting(beside(), &[region(&whole_lines())]));
    writes_the_square(&selecting(beside(), &entities(&LINES)));
    charges(
        &selecting(beside(), &whole),
        "its profile has several regions",
    );
    let inside = || {
        let mut sketch = square();
        sketch.entity("ellipse", ellipse((SIDE / 2.0, SIDE / 2.0)), &[]);
        sketch
    };
    charges(
        &selecting(inside(), &[region(&whole_lines())]),
        "other curves of its sketch divide its profile",
    );
    charges(
        &selecting(inside(), &whole),
        "a curve of its profile is not written",
    );
    let text = |targets: &[PickTarget]| {
        let mut sketch = square();
        sketch.entity("text", circle((0.0, 0.0), SIDE), &[]);
        let mut ir = selecting(sketch, targets);
        for entity in &mut ir.design.sketch_entities {
            if entity.id == entity_id("profile", "text") {
                entity.definition = EntityDefinition::Defined {
                    form: Box::new(EntityForm::Text(Box::new(
                        json::from_value(cadmpeg_core::json!({"text": {"content": "A"}}))
                            .expect("a text"),
                    ))),
                    solved: None,
                };
            }
        }
        ir
    };
    writes_the_square(&text(&[region(&whole_lines())]));
    charges(&text(&whole), UNREAD);
}

#[test]
fn an_open_curve_inside_the_region_is_named_as_no_entry_of_its_loops() {
    let noted = |start: (f64, f64), end: (f64, f64), target: PickTarget| {
        let mut sketch = square();
        sketch.entity("open", line(start, end), &[]);
        let ir = selecting(sketch, &[target]);
        writes_the_square(&ir);
        loss(&write(&ir).0, "export/record.residual-unavailable")
            .iter()
            .any(|note| note.contains("DR-654"))
    };
    let targets = || {
        [
            PickTarget::Sketch(sketch_id("profile")),
            region(&whole_lines()),
        ]
    };
    for target in targets() {
        // Clear of the boundary, and from a corner of it.
        assert!(noted(
            (0.2 * SIDE, 0.5 * SIDE),
            (0.8 * SIDE, 0.5 * SIDE),
            target.clone()
        ));
        assert!(noted((0.0, 0.0), (0.5 * SIDE, 0.5 * SIDE), target.clone()));
        // Outside the region.
        assert!(!noted((2.0 * SIDE, 0.0), (3.0 * SIDE, 0.0), target));
    }
}

#[test]
fn a_loop_that_meets_the_loop_around_it_is_charged() {
    let mut sketch = square();
    sketch.entity("round", circle((SIDE / 2.0, SIDE / 2.0), SIDE / 2.0), &[]);
    charges(
        &selecting(sketch, &[PickTarget::Sketch(sketch_id("profile"))]),
        NESTED_MEET,
    );
}
