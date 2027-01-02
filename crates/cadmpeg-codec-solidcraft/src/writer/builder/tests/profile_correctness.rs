// SPDX-License-Identifier: Apache-2.0
//! Profile selection, carrier snap, and sketch dimensions.
//!
//! Pure assertions run without `solidcraft-cli`. Evaluation runs when the
//! binary is present, and fails when `SOLIDCRAFT_CLI` names a missing file.

use super::*;
use crate::test_support::{with_expr, without_assumed_joints};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, Contact, DefiningRole, DistanceAxis, EntityRole, Operand,
    PlanarCurve, RadialMeasure, SketchLoop, SketchRelation,
};
use cadmpeg_ir::design::options::LoopNesting;
use cadmpeg_ir::design::selection::{BoundaryUse, Picked, SketchRegion};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_test_support::design::push_defining_point;
use cadmpeg_test_support::losses::charged_kind;
use cadmpeg_test_support::solidcraft::feature;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

const VOLUME_AGREEMENT_MM3: f64 = 0.05;
const LINE_ANGLE_RESIDUAL_RAD: f64 = 1.0e-9;
const SNAPPED_RADIUS_RESIDUAL_MM: f64 = 1.0e-9;

fn mm(value: f64) -> Dimension<Length> {
    Dimension::Literal(Length::new(value).unwrap())
}

fn radians(value: f64) -> Dimension<Angle> {
    Dimension::Literal(Angle::new(value).unwrap())
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < VOLUME_AGREEMENT_MM3,
        "actual {actual} expected {expected}"
    );
}

fn volume(report: &Value) -> f64 {
    report["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["volume_mm3"].as_f64().unwrap())
        .sum()
}

fn written(ir: &CadIr) -> Value {
    let (output, _, imported, _, losses) = document(ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    let losses = without_assumed_joints(losses);
    assert!(losses.is_empty(), "{losses:?}");
    output
}

fn constraint<'a>(document: &'a Value, sketch: &str, kind: &str) -> &'a Value {
    cadmpeg_test_support::wire::row(
        &feature(document, sketch)["sketch"]["constraints"],
        "type",
        kind,
    )
}

fn expect_solved(name: &str, document: &Value) {
    let _solved = eval_cli(name, document).is_some();
}

fn expect_volume(name: &str, document: &Value, expected: f64) {
    let Some(report) = eval_cli(name, document) else {
        return;
    };
    close(volume(&report), expected);
}

fn entity(key: &str) -> Operand<cadmpeg_ir::design::ops::sketch::Planar> {
    Operand::Entity(design::entity_id(key))
}

fn coincident_origin(ir: &mut CadIr, sketch: &str, point: &str) {
    design::push_constraint(
        ir,
        sketch,
        "origin",
        SketchRelation::Coincident {
            a: entity(point),
            b: Operand::Frame(PrincipalEntity::Origin),
        },
    );
}

fn direction(ir: &mut CadIr, sketch: &str, key: &str, curve: &str, horizontal: bool) {
    let curve = entity(curve);
    let relation = if horizontal {
        SketchRelation::Horizontal { a: curve, b: None }
    } else {
        SketchRelation::Vertical { a: curve, b: None }
    };
    design::push_constraint(ir, sketch, key, relation);
}

fn pin_centers(ir: &mut CadIr, sketch: &str, curves: &[&str]) {
    let mut point = design::entity(
        &design::sketch_id(sketch),
        "center",
        PlanarCurve::Point(design::point(0.0, 0.0)),
    );
    for curve in curves {
        point.roles.push(EntityRole {
            of: design::entity_id(curve),
            role: DefiningRole::Center,
        });
    }
    ir.design.sketch_entities.push(point);
    coincident_origin(ir, sketch, "center");
}

fn radius_param(ir: &mut CadIr, sketch: &str, curve: &str, name: &str, radius: f64) {
    let value = design::push_length(ir, sketch, name, radius);
    design::push_constraint(
        ir,
        sketch,
        name,
        SketchRelation::Radial {
            of: design::entity_id(curve),
            measure: RadialMeasure::Radius,
            value,
        },
    );
}

fn stamp_native(ir: &mut CadIr, feature_name: &str, record: i64) {
    let extrude = design::extrude(ir, feature_name);
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("named picks");
    };
    let mut items = picks.clone().into_vec();
    items[0].native = Some(f3d_native(record));
    extrude.profile.picks = Picks::Named(Members::new(items).unwrap());
}

fn region(sketch: &str, outer: &[&str], holes: &[&[&str]]) -> PickTarget {
    let ring = |keys: &[&str]| {
        keys.iter()
            .map(|key| BoundaryUse::whole(design::entity_id(key)))
            .collect()
    };
    PickTarget::SketchRegion {
        sketch: design::sketch_id(sketch),
        region: SketchRegion {
            outer: ring(outer),
            holes: holes.iter().map(|hole| ring(hole)).collect(),
            ..SketchRegion::new()
        },
    }
}

fn face_regions(ir: &CadIr, sketch: &str) -> Vec<PickTarget> {
    let id = design::sketch_id(sketch);
    let arrangement =
        cadmpeg_ir::design::regions::Arrangement::new(&ir.design.sketch_entities, &id).unwrap();
    let faces = arrangement.faces().unwrap();
    faces
        .faces()
        .iter()
        .map(|face| {
            let ring = |edges: &[cadmpeg_ir::design::regions::FaceUse]| {
                edges
                    .iter()
                    .map(|edge| BoundaryUse {
                        fragment: edge.fragment,
                        ..BoundaryUse::whole(edge.entity.clone())
                    })
                    .collect()
            };
            PickTarget::SketchRegion {
                sketch: id.clone(),
                region: SketchRegion {
                    outer: ring(&face.outer),
                    holes: face.holes.iter().map(|hole| ring(hole)).collect(),
                    ..SketchRegion::new()
                },
            }
        })
        .collect()
}

fn set_profile(ir: &mut CadIr, feature_name: &str, targets: Vec<PickTarget>) {
    let picks = targets.into_iter().map(Picked::new).collect::<Vec<_>>();
    design::extrude(ir, feature_name).profile.picks = Picks::Named(Members::new(picks).unwrap());
}

fn concentric() -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::circle([0.0, 0.0], 7.0),
            design::circle([0.0, 0.0], 3.5),
        ],
    );
    pin_centers(&mut ir, "Sketch", &["Sketch-0", "Sketch-1"]);
    radius_param(&mut ir, "Sketch", "Sketch-0", "outer", 7.0);
    radius_param(&mut ir, "Sketch", "Sketch-1", "inner", 3.5);
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 2.0);
    ir
}

fn annulus() -> f64 {
    PI * (49.0 - 12.25) * 2.0
}

#[test]
fn a_loop_index_selects_the_washer_without_the_inner_disc() {
    let mut ir = concentric();
    let ring = |key| SketchLoop::Boundary(vec![BoundaryUse::whole(design::entity_id(key))]);
    ir.design.sketches[0].loops = vec![SketchLoop::Unread, ring("Sketch-1"), ring("Sketch-0")];
    set_profile(
        &mut ir,
        "Extrude",
        vec![PickTarget::SketchLoopRegion {
            sketch: design::sketch_id("Sketch"),
            outer: 2,
            holes: vec![1],
        }],
    );
    assert_eq!(
        feature(&written(&ir), "Extrude")["profiles"],
        json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}]]})
    );
    design::extrude(&mut ir, "Extrude").loops = Some(LoopNesting::EveryLevel);
    assert!(document(&ir, Encoding::Json, None).is_err());
}

#[test]
fn every_level_revolves_the_full_disc_and_alternate_keeps_the_hole() {
    let mut ir = read_back(&json!({
        "format":"solidcraft/87", "name":"Torus", "units":"mm", "params":[],
        "features":[
            {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},
             "sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true},
                                 {"id":"center","pos":[15,0],"fixed":true}],
                       "curves":[{"id":"c1","type":"circle","c":1,"r":7},
                                 {"id":"c2","type":"circle","c":1,"r":3.5}],
                       "constraints":[]}},
            {"id":2,"name":"Revolve","type":"revolve","sketch":1,
             "profiles":{"type":"all"},"axis":{"type":"sketch_axis","axis":"y"},
             "angle":"360 deg","operation":"new_body"}
        ]
    }));
    let full = written(&ir);
    assert_eq!(feature(&full, "Revolve")["profiles"]["type"], "all");
    expect_volume("torus-all", &full, 30.0 * PI * PI * 49.0);
    let FeatureOperation::Revolve(revolve) = &mut ir.design.features[1].definition.operation else {
        panic!("a revolution");
    };
    assert_eq!(revolve.loops, Some(LoopNesting::EveryLevel));
    revolve.loops = Some(LoopNesting::Alternate);
    let hollow = written(&ir);
    assert_eq!(
        feature(&hollow, "Revolve")["profiles"]["type"],
        "sided_curves"
    );
    expect_volume("torus-alternate", &hollow, 30.0 * PI * PI * (49.0 - 12.25));
}

#[test]
fn a_revolve_about_the_line_of_two_planes_is_written_about_its_stored_axis() {
    let mut ir = read_back(&json!({
        "format":"solidcraft/87", "name":"Ring", "units":"mm", "params":[],
        "features":[
            {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},
             "sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true},
                                 {"id":"center","pos":[12,0],"fixed":true}],
                       "curves":[{"id":"c1","type":"circle","c":1,"r":4}],
                       "constraints":[]}},
            {"id":2,"name":"Revolve","type":"revolve","sketch":1,
             "profiles":{"type":"all"},"axis":{"type":"world","axis":"Y"},
             "angle":"360 deg","operation":"new_body"}
        ]
    }));
    let free = written(&ir);
    let FeatureOperation::Revolve(revolve) = &mut ir.design.features[1].definition.operation else {
        panic!("a revolution");
    };
    let axis = revolve.axis.as_mut().unwrap();
    assert!(axis.inputs.is_empty());
    axis.inputs = [PrincipalEntity::XyPlane, PrincipalEntity::YzPlane]
        .map(|entity| {
            ConstructionInput::coincident(design::picked(PickTarget::Principal {
                entity,
                container: None,
            }))
        })
        .to_vec();

    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    let baked = crate::loss::SolidcraftLossCode::WriterRevolveAxisBaked.kind();
    assert_eq!(losses.iter().filter(|loss| loss.code == baked).count(), 1);
    let record = feature(&output, "Revolve");
    assert_eq!(record["axis"]["type"], "line");
    assert_eq!(record, feature(&free, "Revolve"));
    expect_volume("ring-stored-axis", &output, 24.0 * PI * PI * 16.0);
}

#[test]
fn a_native_sketch_pick_keeps_the_washer_hole() {
    let neutral = written(&concentric());
    assert_eq!(
        feature(&neutral, "Extrude")["profiles"],
        json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}]]})
    );
    expect_volume("washer-neutral-sketch", &neutral, annulus());

    let mut solidcraft_all = neutral.clone();
    solidcraft_all["features"][1]["profiles"] = json!({"type": "all"});
    let mut decoded = read_back(&solidcraft_all);
    let FeatureOperation::Extrude(extrude) = &decoded.design.features[1].definition.operation
    else {
        panic!("an extrusion");
    };
    assert_eq!(extrude.loops, Some(LoopNesting::EveryLevel));
    let mut neutral_with_source = concentric();
    neutral_with_source.source = decoded.source.take();
    design::extrude(&mut neutral_with_source, "Extrude").loops = Some(LoopNesting::Alternate);
    assert_eq!(
        feature(&written(&neutral_with_source), "Extrude")["profiles"],
        feature(&neutral, "Extrude")["profiles"],
    );
    let roundtrip = written(&decoded);
    assert_eq!(feature(&roundtrip, "Extrude")["profiles"]["type"], "all");
    expect_volume("washer-every-level", &roundtrip, PI * 49.0 * 2.0);

    let mut holed = concentric();
    stamp_native(&mut holed, "Extrude", 218);
    let holed = written(&holed);
    assert_eq!(
        feature(&holed, "Extrude")["profiles"],
        json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}]]})
    );
    expect_volume("washer-annulus", &holed, annulus());
    expect_volume(
        "washer-outer-8",
        &with_expr(&holed, "outer", "8 mm"),
        PI * (64.0 - 12.25) * 2.0,
    );
    expect_volume(
        "washer-inner-2",
        &with_expr(&holed, "inner", "2 mm"),
        PI * (49.0 - 4.0) * 2.0,
    );

    let mut selected = concentric();
    set_profile(
        &mut selected,
        "Extrude",
        vec![region("Sketch", &["Sketch-0"], &[&["Sketch-1"]])],
    );
    let selected = written(&selected);
    assert_eq!(
        feature(&selected, "Extrude")["profiles"],
        json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}]]})
    );
    expect_volume("washer-region", &selected, annulus());

    let mut ellipse = design::cube();
    design::push_sketch(
        &mut ellipse,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![PlanarCurve::Ellipse {
            center: design::point(0.0, 0.0),
            major: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [
                cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
                cadmpeg_ir::scalar::PositiveLength::new(3.0).unwrap(),
            ],
            range: None,
        }],
    );
    design::push_extrusion(&mut ellipse, "Extrude", "Sketch", Boolean::NewBody, 2.0);
    stamp_native(&mut ellipse, "Extrude", 301);
    let ellipse_doc = written(&ellipse);
    assert_eq!(feature(&ellipse_doc, "Extrude")["profiles"]["type"], "all");
    expect_volume("ellipse-native-sketch", &ellipse_doc, PI * 5.0 * 3.0 * 2.0);
}

#[test]
fn a_rectangle_region_keeps_its_circular_hole() {
    let mut curves = design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]]);
    curves.push(design::circle([5.0, 3.0], 1.0));
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        curves,
    );
    radius_param(&mut ir, "Sketch", "Sketch-4", "hole", 1.0);
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 2.0);
    set_profile(
        &mut ir,
        "Extrude",
        vec![region(
            "Sketch",
            &["Sketch-0", "Sketch-1", "Sketch-2", "Sketch-3"],
            &[&["Sketch-4"]],
        )],
    );
    let output = written(&ir);
    assert_eq!(
        feature(&output, "Extrude")["profiles"],
        json!({"type": "sided_curves", "loops": [[
            {"curve": "c1", "side": "left"},
            {"curve": "c2", "side": "left"},
            {"curve": "c3", "side": "left"},
            {"curve": "c4", "side": "left"}
        ]]})
    );
    expect_volume("frame-hole", &output, (60.0 - PI) * 2.0);
    expect_volume(
        "frame-hole-2",
        &with_expr(&output, "hole", "2 mm"),
        (60.0 - 4.0 * PI) * 2.0,
    );
}

#[test]
fn side_by_side_faces_and_a_native_cut_follow_even_odd_regions() {
    let mut ir = design::cube();
    let mut curves = design::polygon(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
    curves.extend(design::polygon(&[
        [6.0, 0.0],
        [10.0, 0.0],
        [10.0, 4.0],
        [6.0, 4.0],
    ]));
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        curves,
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 2.0);
    let plain = written(&ir);
    assert_eq!(feature(&plain, "Extrude")["profiles"]["type"], "all");
    expect_volume("squares-all", &plain, 64.0);

    stamp_native(&mut ir, "Extrude", 218);
    let sided = written(&ir);
    let profiles = &feature(&sided, "Extrude")["profiles"];
    assert_eq!(profiles["type"], "sided_curves");
    assert_eq!(profiles["loops"].as_array().unwrap().len(), 2);
    expect_volume("squares-sided", &sided, 64.0);

    let mut plate = design::cube();
    design::push_sketch(
        &mut plate,
        "Plate",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]),
    );
    design::push_extrusion(&mut plate, "PlateExtrude", "Plate", Boolean::NewBody, 2.0);
    design::push_sketch(
        &mut plate,
        "Washer",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::circle([10.0, 10.0], 7.0),
            design::circle([10.0, 10.0], 3.5),
        ],
    );
    cut_of(&mut plate, "Cut", "Washer", "PlateExtrude", 2.0);
    stamp_native(&mut plate, "Cut", 5999);
    let cut = written(&plate);
    assert_eq!(feature(&cut, "Cut")["profiles"]["type"], "sided_curves");
    expect_volume("washer-cut", &cut, 800.0 - annulus());
}

#[test]
fn an_arc_stored_with_the_end_first_is_the_long_turn() {
    let sector = |start: f64, end: f64| {
        let radius = 10.0;
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch",
            design::frame(UnitVector3::Z_AXIS),
            vec![
                design::arc([0.0, 0.0], radius, start, end),
                design::line([radius * end.cos(), radius * end.sin()], [0.0, 0.0]),
                design::line([0.0, 0.0], [radius * start.cos(), radius * start.sin()]),
            ],
        );
        design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 2.0);
        ir
    };
    let quarter = written(&sector(0.0, FRAC_PI_2));
    assert_eq!(feature(&quarter, "Extrude")["profiles"]["type"], "all");
    expect_volume("quarter-disk", &quarter, 50.0 * PI);
    let complement = written(&sector(FRAC_PI_2, 0.0));
    expect_volume("three-quarter-disk", &complement, 150.0 * PI);
}

fn sketch3_area() -> f64 {
    let quad = [
        [-2.500_000_037_252_903, 12.247_448_706_311_674],
        [-2.500_000_037_252_903, 15.000_000_223_517_418],
        [2.500_000_037_252_903, 15.000_000_223_517_418],
        [2.500_000_037_252_903, 12.247_448_706_311_674],
    ];
    let mut shoelace = 0.0_f64;
    for index in 0..quad.len() {
        let next = (index + 1) % quad.len();
        shoelace += quad[index][0] * quad[next][1] - quad[next][0] * quad[index][1];
    }
    let sweep = 1.772_154_250_626_914_f64 - 1.369_438_402_962_879_f64;
    let segment = 12.5 * 12.5 * 0.5 * (sweep - sweep.sin());
    shoelace.abs() * 0.5 - segment
}

fn sketch3() -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch3",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::line(
                [-2.500_000_037_252_903, 15.000_000_223_517_418],
                [2.500_000_037_252_903, 15.000_000_223_517_418],
            ),
            design::line(
                [2.500_000_037_252_903, 15.000_000_223_517_418],
                [2.500_000_037_252_903, 12.247_448_706_311_674],
            ),
            design::line(
                [-2.500_000_037_252_903, 12.247_448_706_311_674],
                [-2.500_000_037_252_903, 15.000_000_223_517_418],
            ),
            design::line(
                [-2.500_000_037_252_903, 15.000_000_223_517_418],
                [0.0, 12.500_000_186_264_515],
            ),
            design::line(
                [2.500_000_037_252_903, 15.000_000_223_517_418],
                [0.0, 12.500_000_186_264_515],
            ),
            design::arc(
                [0.0, 0.0],
                12.5,
                1.369_438_402_962_879,
                1.772_154_250_626_914,
            ),
        ],
    );
    pin_centers(&mut ir, "Sketch3", &["Sketch3-5"]);
    design::push_constraint(
        &mut ir,
        "Sketch3",
        "diameter",
        SketchRelation::Radial {
            of: design::entity_id("Sketch3-5"),
            measure: RadialMeasure::Diameter,
            value: mm(25.0),
        },
    );
    direction(&mut ir, "Sketch3", "flat", "Sketch3-0", true);
    design::push_constraint(
        &mut ir,
        "Sketch3",
        "square",
        SketchRelation::Perpendicular {
            a: entity("Sketch3-1"),
            b: entity("Sketch3-0"),
        },
    );
    design::push_constraint(
        &mut ir,
        "Sketch3",
        "parallel",
        SketchRelation::Parallel {
            a: entity("Sketch3-2"),
            b: entity("Sketch3-1"),
        },
    );
    design::push_extrusion(&mut ir, "Extrude4", "Sketch3", Boolean::NewBody, 2.0);
    let regions = face_regions(&ir, "Sketch3");
    assert_eq!(regions.len(), 3, "the gapped sketch still has three faces");
    set_profile(&mut ir, "Extrude4", regions);
    ir
}

#[test]
fn the_off_circle_apex_still_selects_all_three_regions() {
    let output = written(&sketch3());
    let points = feature(&output, "Sketch3")["sketch"]["points"]
        .as_array()
        .unwrap();
    let (x, y) = points
        .iter()
        .filter_map(|point| {
            let x = point["pos"][0].as_f64()?;
            let y = point["pos"][1].as_f64()?;
            Some((x, y))
        })
        .min_by(|left, right| {
            let left_gap = left.0.hypot(left.1 - 12.5);
            let right_gap = right.0.hypot(right.1 - 12.5);
            left_gap.total_cmp(&right_gap)
        })
        .unwrap();
    assert!((x.hypot(y) - 12.5).abs() <= SNAPPED_RADIUS_RESIDUAL_MM);
    let loops = feature(&output, "Extrude4")["profiles"]["loops"]
        .as_array()
        .unwrap();
    for expected in [
        json!([
            {"curve": "c1", "side": "right"},
            {"curve": "c4", "side": "left"},
            {"curve": "c5", "side": "right"}
        ]),
        json!([
            {"curve": "c2", "side": "right"},
            {"curve": "c5", "side": "left"},
            {"curve": "c6", "side": "outside"}
        ]),
        json!([
            {"curve": "c3", "side": "right"},
            {"curve": "c4", "side": "right"},
            {"curve": "c6", "side": "outside"}
        ]),
    ] {
        assert!(loops.contains(&expected), "{loops:?} missing {expected}");
    }
    expect_volume("sketch3-regions", &output, sketch3_area() * 2.0);
}

fn framed_rectangle(width: f64, height: f64) -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]]),
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "origin",
        [0.0, 0.0],
        &[
            ("Sketch-0", DefiningRole::Start),
            ("Sketch-3", DefiningRole::End),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "far",
        [width, 0.0],
        &[
            ("Sketch-0", DefiningRole::End),
            ("Sketch-1", DefiningRole::Start),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "high",
        [0.0, height],
        &[
            ("Sketch-2", DefiningRole::End),
            ("Sketch-3", DefiningRole::Start),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "corner",
        [width, height],
        &[
            ("Sketch-1", DefiningRole::End),
            ("Sketch-2", DefiningRole::Start),
        ],
    );
    coincident_origin(&mut ir, "Sketch", "origin");
    direction(&mut ir, "Sketch", "bottom", "Sketch-0", true);
    direction(&mut ir, "Sketch", "top", "Sketch-2", true);
    direction(&mut ir, "Sketch", "right", "Sketch-1", false);
    direction(&mut ir, "Sketch", "left", "Sketch-3", false);
    ir
}

fn point_line(
    value: Dimension<Length>,
    doubled: Option<bool>,
) -> SketchRelation<cadmpeg_ir::design::ops::sketch::Planar> {
    SketchRelation::Distance {
        a: entity("high"),
        b: entity("Sketch-0"),
        along: None,
        doubled,
        sides: None,
        value,
    }
}

#[test]
fn point_line_distance_and_linear_diameter_edit() {
    let mut ir = framed_rectangle(10.0, 4.0);
    let height = design::push_length(&mut ir, "Sketch", "height", 4.0);
    design::push_constraint(&mut ir, "Sketch", "height", point_line(height, None));
    design::push_constraint(
        &mut ir,
        "Sketch",
        "width",
        SketchRelation::Length {
            of: vec![design::entity_id("Sketch-0")],
            value: mm(10.0),
        },
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    let output = written(&ir);
    assert_eq!(
        constraint(&output, "Sketch", "point_line_distance")["param"],
        "height"
    );
    expect_volume("point-line", &output, 40.0);
    expect_volume("point-line-6", &with_expr(&output, "height", "6 mm"), 60.0);

    let mut ir = framed_rectangle(10.0, 4.0);
    let diameter = design::push_length(&mut ir, "Sketch", "diameter", 8.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "diameter",
        point_line(diameter, Some(true)),
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "width",
        SketchRelation::Length {
            of: vec![design::entity_id("Sketch-0")],
            value: mm(10.0),
        },
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    let output = written(&ir);
    assert_eq!(
        constraint(&output, "Sketch", "linear_diameter")["value"],
        8.0
    );
    assert_eq!(
        constraint(&output, "Sketch", "linear_diameter")["param"],
        "diameter"
    );
    expect_volume("linear-diameter", &output, 40.0);
    expect_volume(
        "linear-diameter-12",
        &with_expr(&output, "diameter", "12 mm"),
        60.0,
    );

    let decoded = read_back(&output);
    assert!(decoded.design.sketch_constraints.iter().any(|item| {
        matches!(
            item.relation,
            SketchRelation::Distance {
                doubled: Some(true),
                ..
            }
        )
    }));
}

#[test]
fn a_line_length_edits_the_rectangle_width() {
    let mut ir = framed_rectangle(10.0, 4.0);
    let width = design::push_length(&mut ir, "Sketch", "width", 10.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "width",
        SketchRelation::Length {
            of: vec![design::entity_id("Sketch-0")],
            value: width,
        },
    );
    design::push_constraint(&mut ir, "Sketch", "height", point_line(mm(4.0), None));
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    let output = written(&ir);
    assert_eq!(constraint(&output, "Sketch", "length")["param"], "width");
    expect_volume("line-length", &output, 40.0);
    expect_volume(
        "line-length-12",
        &with_expr(&output, "width", "12 mm"),
        48.0,
    );
}

fn circle_rectangle(radius: f64, left: f64, right: f64, height: f64) -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::circle([0.0, 0.0], radius),
            design::line([left, 0.0], [right, 0.0]),
            design::line([right, 0.0], [right, height]),
            design::line([right, height], [left, height]),
            design::line([left, height], [left, 0.0]),
        ],
    );
    pin_centers(&mut ir, "Sketch", &["Sketch-0"]);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "radius",
        SketchRelation::Radial {
            of: design::entity_id("Sketch-0"),
            measure: RadialMeasure::Radius,
            value: mm(radius),
        },
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "left",
        [left, 0.0],
        &[
            ("Sketch-1", DefiningRole::Start),
            ("Sketch-4", DefiningRole::End),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "right",
        [right, 0.0],
        &[
            ("Sketch-1", DefiningRole::End),
            ("Sketch-2", DefiningRole::Start),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "high",
        [left, height],
        &[
            ("Sketch-3", DefiningRole::End),
            ("Sketch-4", DefiningRole::Start),
        ],
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "level",
        SketchRelation::Horizontal {
            a: Operand::Frame(PrincipalEntity::Origin),
            b: Some(entity("left")),
        },
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "anchor",
        SketchRelation::Distance {
            a: Operand::Frame(PrincipalEntity::Origin),
            b: entity("right"),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            sides: None,
            value: mm(right),
        },
    );
    direction(&mut ir, "Sketch", "bottom", "Sketch-1", true);
    direction(&mut ir, "Sketch", "top", "Sketch-3", true);
    direction(&mut ir, "Sketch", "side", "Sketch-2", false);
    direction(&mut ir, "Sketch", "edge", "Sketch-4", false);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "tall",
        SketchRelation::Distance {
            a: entity("high"),
            b: entity("Sketch-1"),
            along: None,
            doubled: None,
            sides: None,
            value: mm(height),
        },
    );
    ir
}

#[test]
fn circle_edge_distances_edit_and_keep_their_regime() {
    let mut ir = circle_rectangle(5.0, 10.0, 18.0, 4.0);
    let gap = design::push_length(&mut ir, "Sketch", "gap", 5.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        SketchRelation::Distance {
            a: entity("left"),
            b: entity("Sketch-0"),
            along: None,
            doubled: None,
            sides: None,
            value: gap,
        },
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    set_profile(
        &mut ir,
        "Extrude",
        vec![region(
            "Sketch",
            &["Sketch-1", "Sketch-2", "Sketch-3", "Sketch-4"],
            &[],
        )],
    );
    let output = written(&ir);
    let record = constraint(&output, "Sketch", "point_circle_distance");
    assert!(record.get("inside").is_none());
    assert_eq!(record["param"], "gap");
    expect_volume("point-circle", &output, 32.0);
    expect_volume("point-circle-7", &with_expr(&output, "gap", "7 mm"), 24.0);

    let mut ir = circle_rectangle(4.0, 10.0, 16.0, 10.0);
    let gap = design::push_length(&mut ir, "Sketch", "gap", 6.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        SketchRelation::Distance {
            a: entity("Sketch-4"),
            b: entity("Sketch-0"),
            along: None,
            doubled: None,
            sides: None,
            value: gap,
        },
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    set_profile(
        &mut ir,
        "Extrude",
        vec![region(
            "Sketch",
            &["Sketch-1", "Sketch-2", "Sketch-3", "Sketch-4"],
            &[],
        )],
    );
    let output = written(&ir);
    assert!(constraint(&output, "Sketch", "line_circle_distance")
        .get("inside")
        .is_none());
    expect_volume("line-circle", &output, 60.0);
    expect_volume("line-circle-8", &with_expr(&output, "gap", "8 mm"), 40.0);

    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::circle([0.0, 0.0], 10.0),
            design::circle([0.0, 0.0], 4.0),
        ],
    );
    pin_centers(&mut ir, "Sketch", &["Sketch-0", "Sketch-1"]);
    radius_param(&mut ir, "Sketch", "Sketch-0", "outer", 10.0);
    let gap = design::push_length(&mut ir, "Sketch", "gap", 6.0);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        SketchRelation::Distance {
            a: entity("Sketch-0"),
            b: entity("Sketch-1"),
            along: None,
            doubled: None,
            sides: None,
            value: gap,
        },
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    stamp_native(&mut ir, "Extrude", 218);
    let output = written(&ir);
    assert_eq!(
        constraint(&output, "Sketch", "circle_circle_distance")["circles"],
        "nested"
    );
    expect_volume("circles-nested", &output, PI * (100.0 - 16.0));
    expect_volume(
        "circles-nested-2",
        &with_expr(&output, "gap", "2 mm"),
        PI * (100.0 - 64.0),
    );
}

fn diagonal(relation: SketchRelation<cadmpeg_ir::design::ops::sketch::Planar>) -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::line([0.0, 0.0], [2.0, 2.0]),
            design::line([2.0, 2.0], [2.0, 0.0]),
            design::line([2.0, 0.0], [0.0, 0.0]),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "origin",
        [0.0, 0.0],
        &[
            ("Sketch-0", DefiningRole::Start),
            ("Sketch-2", DefiningRole::End),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "top",
        [2.0, 2.0],
        &[
            ("Sketch-0", DefiningRole::End),
            ("Sketch-1", DefiningRole::Start),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "right",
        [2.0, 0.0],
        &[
            ("Sketch-1", DefiningRole::End),
            ("Sketch-2", DefiningRole::Start),
        ],
    );
    coincident_origin(&mut ir, "Sketch", "origin");
    direction(&mut ir, "Sketch", "base", "Sketch-2", true);
    direction(&mut ir, "Sketch", "rise", "Sketch-1", false);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "width",
        SketchRelation::Length {
            of: vec![design::entity_id("Sketch-2")],
            value: mm(2.0),
        },
    );
    design::push_constraint(&mut ir, "Sketch", "angle", relation);
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
    ir
}

fn directed(
    first: Operand<cadmpeg_ir::design::ops::sketch::Planar>,
    second: Operand<cadmpeg_ir::design::ops::sketch::Planar>,
    value: f64,
) -> SketchRelation<cadmpeg_ir::design::ops::sketch::Planar> {
    SketchRelation::Angle {
        between: AngleOperands::Between([first, second]),
        sector: Some(AngleSector::Directed {
            second_reversed: false,
            clockwise: false,
        }),
        value: radians(value),
    }
}

#[test]
fn an_axis_angle_keeps_the_line_in_its_quadrant() {
    let line = entity("Sketch-0");
    let x = Operand::Frame(PrincipalEntity::XAxis);
    let y = Operand::Frame(PrincipalEntity::YAxis);
    let cases = [
        (
            "x-none",
            SketchRelation::Angle {
                between: AngleOperands::Between([x.clone(), line.clone()]),
                sector: None,
                value: radians(FRAC_PI_4),
            },
        ),
        ("x-first", directed(x.clone(), line.clone(), FRAC_PI_4)),
        ("y-first", directed(y, line.clone(), -FRAC_PI_4)),
        ("x-second", directed(line, x, -FRAC_PI_4)),
    ];
    for (name, relation) in cases {
        let output = written(&diagonal(relation));
        let angle = constraint(&output, "Sketch", "line_angle")["value"]
            .as_f64()
            .unwrap();
        assert!(
            (angle - FRAC_PI_4).abs() <= LINE_ANGLE_RESIDUAL_RAD,
            "{name} emitted {angle}"
        );
        let Some(report) = eval_cli(name, &output) else {
            continue;
        };
        close(volume(&report), 2.0);
        let y_max = report["bodies"][0]["bbox"]["max"][1].as_f64().unwrap();
        assert!(y_max > 0.0, "{name} bbox y {y_max}");
    }
}

#[test]
fn a_tangent_contact_is_lowered_onto_both_curves() {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::circle([0.0, 0.0], 5.0),
            design::line([5.0, -5.0], [5.0, 5.0]),
        ],
    );
    ir.design.sketch_entities.push(design::entity(
        &design::sketch_id("Sketch"),
        "touch",
        PlanarCurve::Point(design::point(5.0, 0.0)),
    ));
    design::push_constraint(
        &mut ir,
        "Sketch",
        "touch",
        SketchRelation::Tangent {
            a: entity("Sketch-0"),
            b: entity("Sketch-1"),
            contact: Some(Contact::Via(design::entity_id("touch"))),
        },
    );
    let output = written(&ir);
    let constraints = feature(&output, "Sketch")["sketch"]["constraints"]
        .as_array()
        .unwrap();
    assert_eq!(constraints.len(), 3);
    assert_eq!(constraints[0]["type"], "tangent");
    assert!(constraints[1..]
        .iter()
        .all(|item| item["type"] == "point_on_curve"));
    expect_solved("tangent-via", &output);

    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![
            design::arc([0.0, 5.0], 5.0, -FRAC_PI_2, 0.0),
            design::line([0.0, 0.0], [-6.0, 0.0]),
        ],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "arc-end",
        [0.0, 0.0],
        &[("Sketch-0", DefiningRole::Start)],
    );
    push_defining_point(
        &mut ir,
        "Sketch",
        "line-end",
        [0.0, 0.0],
        &[("Sketch-1", DefiningRole::Start)],
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "meet",
        SketchRelation::Tangent {
            a: entity("Sketch-0"),
            b: entity("Sketch-1"),
            contact: Some(Contact::Ends([
                design::entity_id("arc-end"),
                design::entity_id("line-end"),
            ])),
        },
    );
    let output = written(&ir);
    let constraints = feature(&output, "Sketch")["sketch"]["constraints"]
        .as_array()
        .unwrap();
    assert!(constraints.iter().any(|item| item["type"] == "tangent"));
    assert!(constraints
        .iter()
        .any(|item| item["type"] == "coincident" && item["p"] != item["q"]));
    expect_solved("tangent-ends", &output);
}

fn push_angle_param(
    ir: &mut CadIr,
    owner: &str,
    key: &str,
    rad: f64,
) -> Dimension<cadmpeg_ir::scalar::Angle> {
    use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
    use cadmpeg_ir::design::parameter::{
        DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
    };
    use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

    let id: cadmpeg_ir::design::ids::ParameterId = format!("test:angle:parameter#{key}")
        .as_str()
        .try_into()
        .unwrap();
    let mag = Node::Number {
        value: NonNegativeReal::new(rad.abs()).unwrap(),
        unit: Unit::from(UnitSymbol::Rad),
    };
    let node = if rad < 0.0 {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(mag),
        }
    } else {
        mag
    };
    ir.design.parameters.push(DesignParameter {
        owner: Some(ParameterOwner::Feature(design::feature_id(owner))),
        name: cadmpeg_core::text::NonBlankString::new(key),
        kind: Some(ValueKind::Quantity(Quantity::ANGLE)),
        value: Some(ParameterValue::Number(FiniteReal::new(rad).unwrap())),
        ..DesignParameter::new(
            id.clone(),
            ir.design.scopes[0].definition.clone(),
            ParameterDefinition::Expression(Expression::Neutral(Neutral(node))),
        )
    });
    Dimension::Parameter(id)
}

#[test]
fn parameterized_non_identity_axis_angle_is_left_out() {
    let line = entity("Sketch-0");
    let x = Operand::Frame(PrincipalEntity::XAxis);
    let y = Operand::Frame(PrincipalEntity::YAxis);
    let build = |a, b, rad: f64| {
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[0.0, 0.0], [2.0, 2.0], [2.0, 0.0]]),
        );
        let theta = push_angle_param(&mut ir, "Sketch", "theta", rad);
        design::push_constraint(
            &mut ir,
            "Sketch",
            "slope",
            SketchRelation::Angle {
                between: AngleOperands::Between([a, b]),
                sector: Some(AngleSector::Directed {
                    second_reversed: false,
                    clockwise: false,
                }),
                value: theta,
            },
        );
        design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 1.0);
        ir
    };
    let identity = written(&build(x.clone(), line.clone(), FRAC_PI_4));
    assert_eq!(
        constraint(&identity, "Sketch", "line_angle")["param"],
        json!("theta")
    );
    for (a, b) in [(y.clone(), line.clone()), (line.clone(), x), (line, y)] {
        let built = built_document(&build(a, b, -FRAC_PI_4), Encoding::Json, None).unwrap();
        let omitted = SolidcraftLossCode::WriterSketchRelationOmitted.kind();
        assert_eq!(charged_kind(&built.losses, &omitted).len(), 1);
    }
}

#[test]
fn ambiguous_circle_edge_gaps_and_self_circle_are_refused() {
    let mut half_radius = design::cube();
    design::push_sketch(
        &mut half_radius,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![design::circle([0.0, 0.0], 10.0)],
    );
    half_radius.design.sketch_entities.push(design::entity(
        &design::sketch_id("Sketch"),
        "pt",
        PlanarCurve::Point(design::point(5.0, 0.0)),
    ));
    design::push_constraint(
        &mut half_radius,
        "Sketch",
        "gap",
        SketchRelation::Distance {
            a: entity("pt"),
            b: entity("Sketch-0"),
            along: None,
            doubled: None,
            sides: None,
            value: mm(5.0),
        },
    );
    assert!(matches!(
        document(&half_radius, Encoding::Json, None),
        Err(CodecError::NotImplemented(_))
    ));

    let mut tangent = design::cube();
    design::push_sketch(
        &mut tangent,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![design::circle([0.0, 0.0], 10.0)],
    );
    tangent.design.sketch_entities.push(design::entity(
        &design::sketch_id("Sketch"),
        "pt",
        PlanarCurve::Point(design::point(10.0, 0.0)),
    ));
    design::push_constraint(
        &mut tangent,
        "Sketch",
        "gap",
        SketchRelation::Distance {
            a: entity("pt"),
            b: entity("Sketch-0"),
            along: None,
            doubled: None,
            sides: None,
            value: mm(0.0),
        },
    );
    assert!(matches!(
        document(&tangent, Encoding::Json, None),
        Err(CodecError::NotImplemented(_))
    ));

    let mut self_circle = design::cube();
    design::push_sketch(
        &mut self_circle,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        vec![design::circle([0.0, 0.0], 10.0)],
    );
    design::push_constraint(
        &mut self_circle,
        "Sketch",
        "self",
        SketchRelation::Distance {
            a: entity("Sketch-0"),
            b: entity("Sketch-0"),
            along: None,
            doubled: None,
            sides: None,
            value: mm(0.0),
        },
    );
    assert!(matches!(
        document(&self_circle, Encoding::Json, None),
        Err(CodecError::NotImplemented(_))
    ));
}

#[test]
fn construction_circle_does_not_block_sketch3_carrier_snap() {
    let mut ir = sketch3();
    let mut reference = design::entity(
        &design::sketch_id("Sketch3"),
        "ref-circle",
        design::circle([0.0, 0.0], 12.5),
    );
    reference.construction = Some(true);
    ir.design.sketch_entities.push(reference);
    let output = written(&ir);
    expect_volume("sketch3-with-construction-circle", &output, 25.838);
}

fn read_back(document: &Value) -> CadIr {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_test_support::EditableDecodeResult;
    use std::io::Cursor;
    EditableDecodeResult::from(
        crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(document).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    )
    .ir()
    .clone()
}
