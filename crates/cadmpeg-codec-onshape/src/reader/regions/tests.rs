// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]
use super::*;
use cadmpeg_core::json;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn edge(name: &str, geometry: Value) -> Edge {
    let record = serde_json::Map::from_iter([("geometry".into(), geometry)]);
    let id = SketchEntityId::mint(name)
        .or_else(|_| SketchEntityId::mint(format!("synthetic:model:sketch-entity#{name}")));
    Edge::new(id.unwrap(), &Value::Object(record)).unwrap()
}

fn half_ring(ellipse: bool, from: f64, to: f64, reverse: bool) -> Ring {
    let geometry = if ellipse {
        json!({"kind":"ellipse","center":{"u":0.0,"v":0.0},"major_radius":2.0,
            "minor_radius":1.0,"major_angle":0.0,"bounds":[from,to]})
    } else {
        json!({"kind":"arc","center":{"u":0.0,"v":0.0},"radius":1.0,"start_angle":from,"end_angle":to})
    };
    let arc = edge("arc", geometry);
    let diameter = edge(
        "diameter",
        json!({"kind":"line", "start":{"u":arc.b[0],"v":arc.b[1]},
        "end":{"u":arc.a[0],"v":arc.a[1]}}),
    );
    let mut edges = vec![(arc, reverse), (diameter, reverse)];
    if reverse {
        edges.reverse();
    }
    Ring { edges }
}

#[test]
fn curved_endpoint_height_crossings_agree_with_lines_and_reversed_uses() {
    for ellipse in [false, true] {
        for reverse in [false, true] {
            let upper = half_ring(ellipse, 0.0, PI, reverse);
            assert!(!upper.contains([-3.0, 0.0]).unwrap());
            assert!(!upper.contains([3.0, 0.0]).unwrap());
            assert!(upper.contains([0.0, 0.5]).unwrap());
            assert!(!upper.contains([0.0, -0.5]).unwrap());
            let lower = half_ring(ellipse, PI, TAU, reverse);
            assert!(!lower.contains([-3.0, 0.0]).unwrap());
            assert!(lower.contains([0.0, -0.5]).unwrap());
            let left = half_ring(ellipse, FRAC_PI_2, 3.0 * FRAC_PI_2, reverse);
            for y in [-1.0, 1.0] {
                assert!(!left.contains([-3.0, y]).unwrap());
            }
            assert!(left.contains([-0.5, 0.0]).unwrap());
        }
    }
}

#[test]
fn full_carrier_seams_and_interior_tangencies_do_not_double_count() {
    for ellipse in [false, true] {
        let g = if ellipse {
            json!({"kind":"ellipse","center":{"u":0.0,"v":0.0},"major_radius":2.0,"minor_radius":1.0,"major_angle":0.0})
        } else {
            json!({"kind":"circle","center":{"u":0.0,"v":0.0},"radius":1.0})
        };
        let ring = Ring {
            edges: vec![(edge("closed", g), false)],
        };
        assert!(ring.contains([0.0, 0.0]).unwrap());
        assert!(!ring.contains([-3.0, 0.0]).unwrap());
        for y in [-1.0, 1.0] {
            assert!(!ring.contains([-3.0, y]).unwrap());
        }
    }
}

#[test]
fn rotated_ellipse_endpoints_near_extrema_keep_crossing_parity() {
    let angle = 0.3_f64;
    let phase = angle.cos().atan2(2.0 * angle.sin());
    for reverse in [false, true] {
        let arc = edge(
            "rotated",
            json!({"kind":"ellipse","center":{"u":0.0,"v":0.0},
            "major_radius":2.0,"minor_radius":1.0,"major_angle":angle,
            "bounds":[phase - 0.0001, phase + 3.0]}),
        );
        let heights = [arc.a[1], arc.b[1]];
        let chord = edge(
            "chord",
            json!({"kind":"line","start":{"u":arc.b[0],"v":arc.b[1]},
            "end":{"u":arc.a[0],"v":arc.a[1]}}),
        );
        let ring = Ring {
            edges: vec![(arc, reverse), (chord, reverse)],
        };
        for y in heights {
            assert!(!ring.contains([-6.0, y]).unwrap());
        }
    }
}

#[test]
fn isolation_certificates_accept_disjoint_arcs_and_keep_contacts_unproven() {
    let arc = |name, radius, from, to| {
        edge(
            name,
            json!({"kind":"arc","center":{"u":0.0,"v":0.0},
        "radius":radius,"start_angle":from,"end_angle":to}),
        )
    };
    let wide = arc("wide", 3.0, 0.0, 1.5 * PI);
    let gap = arc("gap", 3.0, 5.0 * PI / 3.0, 11.0 * PI / 6.0);
    let inner = arc("inner", 1.0, PI / 4.0, 3.0 * PI / 4.0);
    assert!(separated(&wide, &gap).unwrap());
    assert!(separated(&wide, &inner).unwrap());
    let touching = arc("touching", 3.0, 1.5 * PI, 11.0 * PI / 6.0);
    assert!(!separated(&wide, &touching).unwrap());
    let diameter = edge(
        "diameter",
        json!({"kind":"line","start":{"u":-4.0,"v":0.0},"end":{"u":4.0,"v":0.0}}),
    );
    assert!(!separated(&wide, &diameter).unwrap());
}

#[test]
fn isolation_projections_keep_roundoff_near_translated_contacts_unproven() {
    let origin = 1_000_000_000.0;
    let arc = edge(
        "translated",
        json!({"kind":"arc","center":{"u":origin,"v":origin},"radius":2.0,"start_angle":PI/4.0,"end_angle":3.0*PI/4.0}),
    );
    for (gap, proven) in [(0.0, false), (0.000_001, false), (0.001, true)] {
        let line = edge(
            "line",
            json!({"kind":"line","start":{"u":origin-1.0,"v":origin+2.0+gap},"end":{"u":origin+1.0,"v":origin+2.0+gap}}),
        );
        assert_eq!(separated(&arc, &line).unwrap(), proven);
    }
}

fn point2(value: &Value) -> cadmpeg_ir::math::Point2 {
    cadmpeg_ir::math::Point2 {
        u: value["u"].as_f64().unwrap(),
        v: value["v"].as_f64().unwrap(),
    }
}

fn geometry_from_json(g: &Value) -> super::super::sketch::SolvedGeometry {
    match g["kind"].as_str() {
        Some("line") => super::super::sketch::SolvedGeometry::Line {
            start: point2(&g["start"]),
            end: point2(&g["end"]),
        },
        Some("circle") => super::super::sketch::SolvedGeometry::Circle {
            center: point2(&g["center"]),
            radius: g["radius"].as_f64().unwrap(),
        },
        Some("arc") => super::super::sketch::SolvedGeometry::Arc {
            center: point2(&g["center"]),
            radius: g["radius"].as_f64().unwrap(),
            start_angle: g["start_angle"].as_f64().unwrap(),
            end_angle: g["end_angle"].as_f64().unwrap(),
        },
        Some("ellipse") => super::super::sketch::SolvedGeometry::Ellipse {
            center: point2(&g["center"]),
            major_angle: g["major_angle"].as_f64().unwrap(),
            major_radius: g["major_radius"].as_f64().unwrap(),
            minor_radius: g["minor_radius"].as_f64().unwrap(),
            bounds: g.get("bounds").and_then(|bounds| {
                let values = bounds.as_array()?;
                Some([values[0].as_f64()?, values[1].as_f64()?])
            }),
        },
        _ => panic!("{g}"),
    }
}

fn frame_sketches() -> Vec<super::super::sketch::SolvedSketch> {
    stored_frame_sketches(false)
}

fn stored_frame_sketches(clockwise: bool) -> Vec<super::super::sketch::SolvedSketch> {
    use super::super::sketch::{SketchFrame, SolvedEntity, SolvedSketch};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    let corners = if clockwise {
        [[-4.0, -1.0], [-4.0, 1.0], [-2.0, 1.0], [-2.0, -1.0]]
    } else {
        [[-4.0, -1.0], [-2.0, -1.0], [-2.0, 1.0], [-4.0, 1.0]]
    };
    let mut geometries: Vec<Value> = (0..4)
        .map(|i| {
            let [su, sv] = corners[i];
            let [eu, ev] = corners[(i + 1) % 4];
            json!({"kind":"line","start":{"u":su,"v":sv},"end":{"u":eu,"v":ev}})
        })
        .collect();
    geometries.push(json!({"kind":"circle","center":{"u":-3.25,"v":0.0},"radius":0.25}));
    let half = half_ring(false, 0.0, PI, false);
    geometries.extend(half.edges.into_iter().map(|(e, _)| e.geometry));
    let entities: Vec<_> = geometries
        .into_iter()
        .enumerate()
        .map(|(i, g)| SolvedEntity {
            id: SketchEntityId::mint(format!("synthetic:model:sketch-entity#{i}")).unwrap(),
            construction: false,
            endpoint_refs: Vec::new(),
            geometry: geometry_from_json(&g),
        })
        .collect();
    vec![SolvedSketch {
        id: SketchId::mint("synthetic:model:sketch#frame").unwrap(),
        owner: "synthetic:model:feature#frame".into(),
        name: None,
        frame: SketchFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities,
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    }]
}

#[test]
fn unrelated_semicircle_does_not_enclose_the_rectangle_hole_witness() {
    let sketches = frame_sketches();
    let witness = edge(
        "synthetic:model:sketch-entity#4",
        json!({"kind":"circle","center":{"u":-3.25,"v":0.0},"radius":0.25}),
    );
    assert_eq!(witness.a, [-3.0, 0.0]);
    let region = exterior_region(
        "synthetic:model:sketch#frame",
        &[witness],
        &sketches,
        &mut Recovery::default(),
    )
    .unwrap();
    assert_eq!(region.outer.len(), 4);
    assert_eq!(region.holes.len(), 1);
}

#[test]
fn a_line_that_ends_on_the_outer_loop_from_outside_does_not_divide_the_face() {
    for (from, divides) in [([-3.0, 3.0], false), ([-3.0, 0.5], true)] {
        let mut sketches = frame_sketches();
        let mut added = sketches[0].entities[0].clone();
        added.id =
            cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:model:sketch-entity#added")
                .unwrap();
        added.geometry = geometry_from_json(&line(from, [-3.0, 1.0]));
        sketches[0].entities.push(added);
        let witness = edge(
            "synthetic:model:sketch-entity#4",
            json!({"kind":"circle","center":{"u":-3.25,"v":0.0},"radius":0.25}),
        );
        let region = exterior_region(
            "synthetic:model:sketch#frame",
            &[witness],
            &sketches,
            &mut Recovery::default(),
        );
        assert_eq!(region.is_err(), divides);
    }
}

#[test]
fn a_loop_that_only_touches_the_outer_loop_from_outside_does_not_change_the_face() {
    let circle = |u: f64, v: f64, radius: f64| {
        vec![json!({"kind":"circle","center":{"u":u,"v":v},"radius":radius})]
    };
    let polygon = |corners: &[[f64; 2]]| {
        (0..corners.len())
            .map(|i| line(corners[i], corners[(i + 1) % corners.len()]))
            .collect::<Vec<_>>()
    };
    for (name, added, refused) in [
        ("touches at its seam", circle(-5.0, 0.0, 1.0), false),
        ("touches away from its seam", circle(-3.0, 1.5, 0.5), false),
        ("crosses", circle(-2.0, 0.0, 0.5), true),
        ("touches from inside", circle(-3.75, -0.5, 0.25), true),
        (
            "touches with a corner",
            polygon(&[[-3.0, 1.0], [-2.5, 2.0], [-3.5, 2.0]]),
            false,
        ),
        (
            "runs along a side",
            polygon(&[[-3.5, 1.0], [-2.5, 1.0], [-2.5, 2.0], [-3.5, 2.0]]),
            false,
        ),
        (
            "crosses with a corner",
            polygon(&[[-3.0, 0.5], [-2.5, 2.0], [-3.5, 2.0]]),
            true,
        ),
    ] {
        let mut sketches = frame_sketches();
        for (index, geometry) in added.iter().enumerate() {
            let mut entity = sketches[0].entities[0].clone();
            entity.id =
                SketchEntityId::mint(format!("synthetic:model:sketch-entity#added-{index}"))
                    .unwrap();
            entity.geometry = geometry_from_json(geometry);
            sketches[0].entities.push(entity);
        }
        let witness = edge(
            "synthetic:model:sketch-entity#4",
            json!({"kind":"circle","center":{"u":-3.25,"v":0.0},"radius":0.25}),
        );
        let region = exterior_region(
            "synthetic:model:sketch#frame",
            &[witness],
            &sketches,
            &mut Recovery::default(),
        );
        assert_eq!(region.is_err(), refused, "{name}");
        if let Ok(region) = region {
            assert_eq!((region.outer.len(), region.holes.len()), (4, 1), "{name}");
        }
    }
}

#[test]
fn long_escaped_ids_exhaust_bytes_before_boundary_expansion() {
    let mut sketches = frame_sketches();
    sketches[0].entities[0].id = cadmpeg_ir::design::ids::SketchEntityId::mint(format!(
        "synthetic:model:sketch-entity#{}",
        "quoted\"".repeat(512)
    ))
    .unwrap();
    let witness = edge(
        "synthetic:model:sketch-entity#4",
        json!({"kind":"circle","center":{"u":-3.25,"v":0.0},"radius":0.25}),
    );
    let mut recovery = Recovery::default();
    recovery.budget.bytes = 1024;
    assert_eq!(
        exterior_region(
            "synthetic:model:sketch#frame",
            &[witness],
            &sketches,
            &mut recovery
        )
        .unwrap_err(),
        BUDGET_LOSS
    );
    assert_eq!(recovery.budget.bytes, 0);
    assert!(recovery.budget.output > 0);
    assert_eq!(recovery.check().unwrap_err(), BUDGET_LOSS);
    let work = recovery.budget.work;
    assert_eq!(recovery.budget.work(1).unwrap_err(), BUDGET_LOSS);
    assert_eq!(recovery.budget.work, work);
}

#[test]
fn cached_topology_still_charges_cumulative_output_and_work() {
    for output_limited in [false, true] {
        let sketches = frame_sketches();
        let witness = edge(
            "synthetic:model:sketch-entity#4",
            json!({"kind":"circle","center":{"u":-3.25,"v":0.0},"radius":0.25}),
        );
        let mut recovery = Recovery::default();
        if output_limited {
            recovery.budget.output = 10;
        } else {
            recovery.budget.work = 200;
        }
        exterior_region(
            "synthetic:model:sketch#frame",
            std::slice::from_ref(&witness),
            &sketches,
            &mut recovery,
        )
        .unwrap();
        let after_first = recovery.budget.work;
        exterior_region(
            "synthetic:model:sketch#frame",
            std::slice::from_ref(&witness),
            &sketches,
            &mut recovery,
        )
        .unwrap();
        assert_eq!(recovery.loops.len(), 1);
        if !output_limited {
            eprintln!(
                "Cached recovery: first {} work units, next {} work units",
                200 - after_first,
                after_first - recovery.budget.work
            );
        }
        if !output_limited {
            assert!(after_first - recovery.budget.work < 200 - after_first);
        }
        let mut refused = false;
        for _ in 0..20 {
            if let Err(reason) = exterior_region(
                "synthetic:model:sketch#frame",
                std::slice::from_ref(&witness),
                &sketches,
                &mut recovery,
            ) {
                assert_eq!(reason, BUDGET_LOSS);
                refused = true;
                break;
            }
        }
        assert!(refused);
    }
}

/// Twice the signed area of a boundary made of line uses and one full circle.
fn signed_area(sketches: &[super::super::sketch::SolvedSketch], uses: &[RingUse]) -> f64 {
    let find = |id: &SketchEntityId| {
        sketches
            .iter()
            .flat_map(|sketch| sketch.entities.iter())
            .find(|entity| entity.id == *id)
            .map(|entity| entity.geometry.json())
            .unwrap()
    };
    if let [one] = uses {
        let radius = find(&one.entity)["radius"].as_f64().unwrap();
        let sign = if one.reversed { -1.0 } else { 1.0 };
        return sign * 2.0 * PI * radius * radius;
    }
    uses.iter()
        .map(|u| {
            let g = find(&u.entity);
            let point = |key: &str| [g[key]["u"].as_f64().unwrap(), g[key]["v"].as_f64().unwrap()];
            let (a, b) = if u.reversed {
                (point("end"), point("start"))
            } else {
                (point("start"), point("end"))
            };
            a[0] * b[1] - a[1] * b[0]
        })
        .sum()
}

#[test]
fn exterior_region_orients_the_outer_ring_counterclockwise_and_the_hole_clockwise() {
    for clockwise in [false, true] {
        let sketches = stored_frame_sketches(clockwise);
        let witness = edge(
            "synthetic:model:sketch-entity#4",
            json!({"kind":"circle","center":{"u":-3.25,"v":0.0},"radius":0.25}),
        );
        let region = exterior_region(
            "synthetic:model:sketch#frame",
            &[witness],
            &sketches,
            &mut Recovery::default(),
        )
        .unwrap();
        let outer = signed_area(&sketches, &region.outer);
        assert!((outer - 8.0).abs() < 1e-9, "outer {outer}");
        let hole = signed_area(&sketches, &region.holes[0]);
        assert!(hole < 0.0, "hole {hole}");
        assert!(region.holes[0][0].reversed);
    }
}

#[test]
fn oriented_returns_the_requested_sense_from_either_stored_sense() {
    for stored_reverse in [false, true] {
        let ring = half_ring(false, 0.0, PI, stored_reverse);
        let stored_ccw = ring.counterclockwise().unwrap();
        for want in [true, false] {
            let uses = ring.oriented(want).unwrap();
            let rebuilt = Ring {
                edges: uses
                    .iter()
                    .map(|u| {
                        let (e, _) = ring.edges.iter().find(|(e, _)| u.entity == e.id).unwrap();
                        (edge(e.id.as_str(), e.geometry.clone()), u.reversed)
                    })
                    .collect(),
            };
            assert_eq!(rebuilt.counterclockwise().unwrap(), want);
            if stored_ccw == want {
                assert_eq!(uses, ring.boundary());
            } else {
                let flipped: Vec<_> = ring.boundary().into_iter().rev().collect();
                assert_eq!(uses.len(), flipped.len());
                for (got, old) in uses.iter().zip(&flipped) {
                    assert_eq!(got.entity, old.entity);
                    assert_ne!(got.reversed, old.reversed);
                }
            }
        }
    }
}

fn line(a: [f64; 2], b: [f64; 2]) -> Value {
    json!({"kind":"line","start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}})
}

fn circle(name: &str, center: [f64; 2], radius: f64) -> Edge {
    edge(
        name,
        json!({"kind":"circle","center":{"u":center[0],"v":center[1]},"radius":radius}),
    )
}

fn ellipse(name: &str, major: f64, minor: f64, angle: f64) -> Edge {
    edge(
        name,
        json!({"kind":"ellipse","center":{"u":0.0,"v":0.0},"major_radius":major,
        "minor_radius":minor,"major_angle":angle}),
    )
}

#[test]
fn line_contact_a_roundoff_past_an_endpoint_is_not_separate() {
    // The two lines share the endpoint (2.61, 1.5). Solving the line parameters in
    // floating point gives u = 1 + 2.2e-16 for the second line.
    let first = edge("first", line([-3.7, -2.45], [2.61, 1.5]));
    let second = edge("second", line([-4.1, 3.93], [2.61, 1.5]));
    assert!(!separated(&first, &second).unwrap());
    assert!(!separated(&second, &first).unwrap());
    assert_eq!(intersections(&first, &second).unwrap().len(), 1);
}

#[test]
fn line_contact_far_past_an_endpoint_is_separate() {
    let first = edge("first", line([-3.7, -2.45], [2.61, 1.5]));
    let second = edge("second", line([-4.1, 3.93], [2.60, 1.5]));
    assert!(separated(&first, &second).unwrap());
}

fn tangent_sketches(sketch: &str) -> Vec<super::super::sketch::SolvedSketch> {
    use super::super::sketch::{Relation, SketchFrame, SolvedRelation, SolvedSketch};
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    let entity = |id: &str| SketchEntityId::mint(id).unwrap();
    vec![SolvedSketch {
        id: SketchId::mint(sketch).unwrap(),
        owner: "synthetic:model:feature#tangent".into(),
        name: None,
        frame: SketchFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities: Vec::new(),
        carriers: Vec::new(),
        relations: vec![SolvedRelation {
            id: SketchConstraintId::mint("synthetic:model:sketch-constraint#0").unwrap(),
            constraint_type: "TANGENT".into(),
            relation: Relation::Tangent {
                first: entity("synthetic:model:sketch-entity#0"),
                second: entity("synthetic:model:sketch-entity#1"),
            },
            operands: Vec::new(),
        }],
        unread: false,
    }]
}

fn tangent_edges() -> Vec<Edge> {
    vec![
        circle("synthetic:model:sketch-entity#0", [0.0, 0.0], 1.0),
        circle("synthetic:model:sketch-entity#1", [2.0, 0.0], 1.0),
    ]
}

#[test]
fn only_a_constraint_of_the_region_sketch_states_a_contact() {
    for (constraint_sketch, attached) in [
        ("synthetic:model:sketch#a", true),
        ("synthetic:model:sketch#b", false),
    ] {
        let sketches = tangent_sketches(constraint_sketch);
        let mut edges = tangent_edges();
        attach_tangencies(
            "synthetic:model:sketch#a",
            &mut edges,
            &sketches,
            &mut Recovery::default().budget,
        )
        .unwrap();
        assert_eq!(
            edges[0]
                .tangent_peers
                .contains(&SketchEntityId::mint("synthetic:model:sketch-entity#1").unwrap()),
            attached,
            "{constraint_sketch}"
        );
    }
}

#[test]
fn coincident_conic_carriers_refuse_instead_of_choosing_roots() {
    let first = ellipse("first", 2.0, 1.0, 0.0);
    for second in [
        ellipse("same", 2.0, 1.0, 0.0),
        ellipse("turned", 2.0, 1.0, PI),
        ellipse("swapped", 1.0, 2.0, FRAC_PI_2),
    ] {
        let reason = carrier_intersections(&first, &second).unwrap_err();
        assert!(reason.contains("coincide"), "{}: {reason}", second.id);
        assert!(
            !separated(&first, &second).unwrap_or(false),
            "{}",
            second.id
        );
    }
    let shifted = edge(
        "shifted",
        json!({"kind":"ellipse","center":{"u":f64::EPSILON,"v":0.0},"major_radius":2.0,
        "minor_radius":1.0,"major_angle":0.0}),
    );
    assert!(carrier_intersections(&first, &shifted).is_err());
}

#[test]
fn contacts_on_the_chart_seam_are_found_once_whatever_the_roundoff() {
    // The unit circles about the origin and (-1, 1) meet at (-1, 0), the point
    // theta = pi of the first, and at (0, 1).
    for step in -6..=6 {
        let x = -1.0 + f64::from(step) * f64::EPSILON;
        let first = circle("first", [0.0, 0.0], 1.0);
        let second = circle("second", [x, 1.0], 1.0);
        let mut points = carrier_intersections(&first, &second).unwrap();
        points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(points.len(), 2, "step {step}: {points:?}");
        assert!(distance(points[0], [-1.0, 0.0]) < 1e-9, "{points:?}");
        assert!(distance(points[1], [0.0, 1.0]) < 1e-9, "{points:?}");
    }
}

#[test]
fn tangent_circles_are_judged_against_their_own_scale() {
    let tiny = 1e-6;
    let first = circle("first", [0.0, 0.0], tiny);
    let mut second = circle("second", [2.0 * tiny + 1e-15, 0.0], tiny);
    assert!(tangent_contact(&first, &second).is_err());
    second = circle("second", [2.0 * tiny, 0.0], tiny);
    let point = tangent_contact(&first, &second).unwrap().unwrap();
    assert!(distance(point, [tiny, 0.0]) <= 1e-12 * tiny);
    // Radii that differ by one unit of roundoff are equal radii.
    let wider = circle("wider", [2.0 + 1e-15, 0.0], 1.0 + f64::EPSILON);
    let unit = circle("unit", [0.0, 0.0], 1.0);
    let point = tangent_contact(&unit, &wider).unwrap().unwrap();
    assert!(distance(point, [1.0, 0.0]) < 1e-9);
}

#[test]
fn a_shifted_biquadratic_keeps_its_four_roots() {
    // (y^2 - 1)(y^2 - 4) with y = x + 0.3: the cancelled linear term of the
    // depressed quartic is roundoff, not data.
    let shift = 0.3;
    let stored = [4.0, 0.0, -5.0, 0.0, 1.0];
    let mut coefficients = vec![0.0; 5];
    let mut power = vec![1.0]; // (x + shift)^k, ascending
    for c in stored {
        for (slot, p) in coefficients.iter_mut().zip(&power) {
            *slot += c * p;
        }
        let mut next = vec![0.0; power.len() + 1];
        for (i, p) in power.iter().enumerate() {
            next[i] += shift * p;
            next[i + 1] += p;
        }
        power = next;
    }
    let mut roots = super::super::intersection::roots(&coefficients).unwrap();
    roots.sort_by(f64::total_cmp);
    for (root, expected) in roots.iter().zip([-2.0, -1.0, 1.0, 2.0]) {
        assert!((root - (expected - shift)).abs() < 1e-9, "{roots:?}");
    }
    assert_eq!(roots.len(), 4);
}

/// Residual bound of a normalized conic equation `|n|^2 - 1` at an
/// intersection point; the carriers are exact closed forms.
const EPS_CONIC_RESIDUAL: f64 = 1e-12;

#[test]
fn rotated_ellipse_carriers_have_all_four_closed_form_intersections() {
    for scale in [1.0, 10.0, 1000.0] {
        let ellipse = |angle: f64| {
            edge(
                "ellipse",
                json!({"kind":"ellipse","center":{"u":0.0,"v":0.0},
                "major_radius":3.0 * scale,"minor_radius":scale,"major_angle":angle}),
            )
        };
        let a = ellipse(0.0);
        let b = ellipse(0.4);
        let points = intersections(&a, &b).unwrap();
        assert_eq!(points.len(), 4, "{points:?}");
        for point in points {
            for conic in [a.conic().unwrap().unwrap(), b.conic().unwrap().unwrap()] {
                let normalized = conic.normalize(point);
                assert!((dot(normalized, normalized) - 1.0).abs() < EPS_CONIC_RESIDUAL);
            }
        }
    }
}

#[test]
fn a_stored_tangent_claim_cannot_hide_a_normal_gap_behind_line_length() {
    let circle = edge(
        "circle",
        json!({"kind":"circle","center":{"u":0.0,"v":0.0},"radius":1.0}),
    );
    let mut line = edge(
        "line",
        json!({"kind":"line","start":{"u":-1e12,"v":10.0},"end":{"u":1e12,"v":10.0}}),
    );
    line.tangent_peers.insert(circle.id.clone());
    assert!(intersections(&line, &circle)
        .unwrap_err()
        .contains("contradicts"));
}

const NATIVE: &str = "Nsketch";

fn trim_sketch(curves: &[(&str, Value)]) -> super::super::sketch::SolvedSketch {
    use super::super::sketch::{SketchFrame, SolvedEntity, SolvedSketch};
    SolvedSketch {
        id: SketchId::mint("synthetic:model:sketch#trim").unwrap(),
        owner: "synthetic:model:feature#trim".into(),
        name: None,
        frame: SketchFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities: curves
            .iter()
            .map(|(name, geometry)| SolvedEntity {
                id: SketchEntityId::mint(id("entity", &format!("{NATIVE}/{name}"))).unwrap(),
                construction: false,
                endpoint_refs: Vec::new(),
                geometry: geometry_from_json(geometry),
            })
            .collect(),
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    }
}

fn source_edge(name: &str) -> Value {
    json!({"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY",
        "operationId":[format!("{NATIVE}.wireOp")],"sketchEntityId":name})
}

fn intersect_vertex(curves: &[&str], order: Option<u64>) -> Value {
    let mut vertex = json!({"entityType":"VERTEX","historyType":"CREATION",
        "queryType":"INTERSECT","operationId":[format!("{NATIVE}.imprint")],
        "derivedFrom":curves.iter().map(|name| source_edge(name)).collect::<Vec<_>>()});
    if let Some(order) = order {
        vertex["disambiguationData"] = json!([{"disambiguationType":"ORDER","order":order}]);
    }
    vertex
}

fn trimmed_edge(first: &Value, second: &Value) -> Value {
    json!({"disambiguationData":[{"disambiguationType":"TOPOLOGY",
        "entities":[[first,1],[second,-1]]}]})
}

fn trim_line(curves: &[(&str, Value)], first: &Value, second: &Value) -> Mapping<[f64; 2]> {
    let sketch = trim_sketch(curves);
    let source = edge("source", curves[0].1.clone());
    line_interval(
        &trimmed_edge(first, second),
        NATIVE,
        "s",
        &source,
        &sketch,
        &BTreeMap::new(),
        &mut false,
    )
    .map(|trim| trim.range)
}

fn assert_interval(interval: [f64; 2], expected: [f64; 2]) {
    for (got, want) in interval.into_iter().zip(expected) {
        assert!((got - want).abs() < 1e-9, "{interval:?} != {expected:?}");
    }
}

#[test]
fn a_line_is_trimmed_at_a_vertex_where_three_curves_meet() {
    let curves = [
        ("s", line([0.0, 0.0], [10.0, 0.0])),
        ("p", line([4.0, -2.0], [4.0, 2.0])),
        ("q", line([2.0, -2.0], [6.0, 2.0])),
        ("r", line([8.0, -1.0], [8.0, 1.0])),
    ];
    let interval = trim_line(
        &curves,
        &intersect_vertex(&["s", "p", "q"], None),
        &intersect_vertex(&["s", "r"], None),
    )
    .unwrap();
    assert_interval(interval, [0.4, 0.8]);
}

#[test]
fn a_vertex_of_curves_that_do_not_share_a_point_refuses() {
    let curves = [
        ("s", line([0.0, 0.0], [10.0, 0.0])),
        ("p", line([4.0, -2.0], [4.0, 2.0])),
        ("q", line([2.0, -2.0], [3.0, 2.0])),
        ("r", line([8.0, -1.0], [8.0, 1.0])),
    ];
    let reason = trim_line(
        &curves,
        &intersect_vertex(&["s", "p", "q"], None),
        &intersect_vertex(&["s", "r"], None),
    )
    .unwrap_err();
    assert!(reason.contains("do not meet at one point"), "{reason}");
}

#[test]
fn a_line_is_trimmed_at_the_two_crossings_of_a_circle_chosen_by_order() {
    let curves = [
        ("s", line([0.0, 0.0], [10.0, 0.0])),
        (
            "c",
            json!({"kind":"circle","center":{"u":5.0,"v":0.0},"radius":2.0}),
        ),
    ];
    let interval = trim_line(
        &curves,
        &intersect_vertex(&["s", "c"], Some(0)),
        &intersect_vertex(&["s", "c"], Some(1)),
    )
    .unwrap();
    assert_interval(interval, [0.3, 0.7]);
}

#[test]
fn two_crossings_without_an_order_stay_ambiguous() {
    let curves = [
        ("s", line([0.0, 0.0], [10.0, 0.0])),
        (
            "c",
            json!({"kind":"circle","center":{"u":5.0,"v":0.0},"radius":2.0}),
        ),
    ];
    let reason = trim_line(
        &curves,
        &intersect_vertex(&["s", "c"], None),
        &intersect_vertex(&["s", "c"], None),
    )
    .unwrap_err();
    assert!(reason.contains("order is ambiguous"), "{reason}");
}

#[test]
fn a_collinear_curve_at_the_vertex_joins_it_only_where_it_touches() {
    let near = [
        ("s", line([0.0, 0.0], [10.0, 0.0])),
        ("p", line([10.0, 0.0], [20.0, 0.0])),
        ("q", line([10.0, -1.0], [10.0, 1.0])),
        ("r", line([4.0, -1.0], [4.0, 1.0])),
    ];
    let interval = trim_line(
        &near,
        &intersect_vertex(&["s", "p", "q"], None),
        &intersect_vertex(&["s", "r"], None),
    )
    .unwrap();
    assert_interval(interval, [0.4, 1.0]);
    let far = [
        ("s", line([0.0, 0.0], [10.0, 0.0])),
        ("p", line([12.0, 0.0], [20.0, 0.0])),
        ("q", line([10.0, -1.0], [10.0, 1.0])),
        ("r", line([4.0, -1.0], [4.0, 1.0])),
    ];
    let reason = trim_line(
        &far,
        &intersect_vertex(&["s", "p", "q"], None),
        &intersect_vertex(&["s", "r"], None),
    )
    .unwrap_err();
    assert!(reason.contains("do not meet at one point"), "{reason}");
}

fn walked(name: &str, from: [f64; 2], to: [f64; 2]) -> Edge {
    let mut edge = edge(name, line(from, to));
    edge.side = 1;
    edge
}

fn join(param: f64, curves: &[&str]) -> Join {
    Join {
        param,
        curves: curves.iter().map(|name| (*name).to_owned()).collect(),
    }
}

/// Three listed edges leave a gap from (4,2) to (0,2); the vertices at the gap name `end` and
/// `start`.
fn gap_case(sketch: &[(&str, Value)], end: &[&str], start: &[&str]) -> (Mapping<bool>, Vec<Edge>) {
    let mut edges = vec![
        walked("A", [0.0, 0.0], [4.0, 0.0]),
        walked("B", [4.0, 0.0], [4.0, 2.0]),
        walked("E", [0.0, 2.0], [0.0, 0.0]),
    ];
    let joins = vec![
        Some([join(0.0, &[]), join(1.0, &[])]),
        Some([join(0.0, &[]), join(1.0, end)]),
        Some([join(0.0, start), join(1.0, &[])]),
    ];
    let solved = trim_sketch(sketch);
    let result = close_boundary(
        &mut edges,
        &joins,
        NATIVE,
        &solved,
        &BTreeMap::new(),
        &mut Recovery::default().budget,
    );
    (result, edges)
}

fn gap_sketch() -> Vec<(&'static str, Value)> {
    vec![
        ("A", line([0.0, 0.0], [4.0, 0.0])),
        ("B", line([4.0, 0.0], [4.0, 2.0])),
        ("E", line([0.0, 2.0], [0.0, 0.0])),
        ("C", line([4.0, 2.0], [1.0, 5.0])),
        ("D", line([0.0, 2.0], [3.0, 5.0])),
    ]
}

#[test]
fn a_boundary_gap_closes_along_two_lines_that_meet_between_its_vertices() {
    let (result, edges) = gap_case(&gap_sketch(), &["C"], &["D"]);
    assert!(result.unwrap());
    assert_eq!(edges.len(), 5);
    let [c, d] = [&edges[3], &edges[4]];
    assert_eq!((c.side, d.side), (1, -1));
    assert!(distance(c.a, [4.0, 2.0]) < 1e-9 && distance(c.b, [2.0, 4.0]) < 1e-9);
    assert!(distance(d.a, [0.0, 2.0]) < 1e-9 && distance(d.b, [2.0, 4.0]) < 1e-9);
    let region = region(edges).unwrap();
    assert!(region.holes.is_empty());
}

#[test]
fn a_boundary_gap_closes_along_one_curve_that_both_vertices_name() {
    let mut sketch = gap_sketch();
    sketch.truncate(3);
    sketch.push(("C", line([4.0, 2.0], [0.0, 2.0])));
    let (result, edges) = gap_case(&sketch, &["C"], &["C"]);
    assert!(result.unwrap());
    assert_eq!(edges.len(), 4);
}

#[test]
fn a_complete_boundary_is_left_alone() {
    let mut edges = vec![
        walked("A", [0.0, 0.0], [4.0, 0.0]),
        walked("B", [4.0, 0.0], [0.0, 0.0]),
    ];
    let joins = vec![None, None];
    let solved = trim_sketch(&gap_sketch());
    let closed = close_boundary(
        &mut edges,
        &joins,
        NATIVE,
        &solved,
        &BTreeMap::new(),
        &mut Recovery::default().budget,
    )
    .unwrap();
    assert!(!closed && edges.len() == 2);
}

#[test]
fn a_boundary_gap_with_two_closing_choices_refuses() {
    let mut sketch = gap_sketch();
    sketch.push(("C2", line([4.0, 2.0], [1.0, 3.5])));
    let (result, _) = gap_case(&sketch, &["C", "C2"], &["D"]);
    let reason = result.unwrap_err();
    assert!(reason.contains("more than one choice"), "{reason}");
}

#[test]
fn a_boundary_gap_whose_vertices_name_no_curve_stays_open() {
    let (result, edges) = gap_case(&gap_sketch(), &["Z"], &["D"]);
    assert!(!result.unwrap());
    assert_eq!(edges.len(), 3);
    assert!(region(edges).unwrap_err().contains("open or ambiguous"));
}

#[test]
fn a_curve_crossing_the_closing_segment_refuses_the_gap() {
    let mut sketch = gap_sketch();
    sketch.push(("F", line([2.0, 2.0], [4.0, 4.0])));
    let (result, _) = gap_case(&sketch, &["C"], &["D"]);
    let reason = result.unwrap_err();
    assert!(reason.contains("crosses the closing curves"), "{reason}");
}

#[test]
fn a_boundary_gap_between_parallel_lines_closes_along_the_one_line_that_crosses_both() {
    let sketch = vec![
        ("A", line([0.0, 0.0], [4.0, 0.0])),
        ("B", line([4.0, 0.0], [4.0, 2.0])),
        ("E", line([0.0, 2.0], [0.0, 0.0])),
        ("C", line([4.0, 2.0], [4.0, 5.0])),
        ("D", line([0.0, 2.0], [0.0, 5.0])),
        ("W", line([0.0, 5.0], [4.0, 5.0])),
    ];
    let (result, edges) = gap_case(&sketch, &["C"], &["D"]);
    assert!(result.unwrap());
    assert_eq!(edges.len(), 6);
    assert!(distance(edges[4].a, [0.0, 5.0]) < 1e-9 && distance(edges[4].b, [4.0, 5.0]) < 1e-9);
    assert_eq!(edges[4].side, -1);
}

fn walk_case(sketch: &[(&str, Value)]) -> (Mapping<bool>, Vec<Edge>) {
    let solved = trim_sketch(sketch);
    let source = solved
        .entities
        .iter()
        .find(|entity| entity.id.as_str() == id("entity", &format!("{NATIVE}/T")))
        .unwrap();
    let mut edges = vec![Edge::new(source.id.clone(), &source.wire(&solved.id)).unwrap()];
    let result = walk_boundary(
        &mut edges,
        &solved,
        &BTreeMap::new(),
        &mut Recovery::default().budget,
    );
    (result, edges)
}

fn walk_sketch() -> Vec<(&'static str, Value)> {
    vec![
        ("T", line([4.0, 2.0], [0.0, 2.0])),
        ("L", line([0.0, 2.0], [0.0, 0.0])),
        ("F", line([0.0, 0.0], [4.0, 0.0])),
        ("R", line([4.0, 0.0], [4.0, 2.0])),
    ]
}

#[test]
fn a_boundary_that_lists_one_edge_closes_along_the_lines_on_its_side() {
    let (result, edges) = walk_case(&walk_sketch());
    assert!(result.unwrap());
    assert_eq!(edges.len(), 4);
    let region = region(edges).unwrap();
    assert!(region.holes.is_empty());
}

#[test]
fn a_line_that_repeats_another_line_counts_once_in_the_walk() {
    let mut sketch = walk_sketch();
    sketch.push(("L2", line([0.0, 0.0], [0.0, 2.0])));
    let (result, edges) = walk_case(&sketch);
    assert!(result.unwrap());
    assert_eq!(edges.len(), 4);
}

#[test]
fn the_walk_turns_toward_the_side_of_the_listed_edge() {
    let mut sketch = walk_sketch();
    sketch.push(("W", line([0.0, 0.0], [-3.0, 0.0])));
    let (result, edges) = walk_case(&sketch);
    assert!(result.unwrap());
    assert_eq!(edges.len(), 4);
    assert!(region(edges).unwrap().holes.is_empty());
}

#[test]
fn a_walk_that_a_crossing_line_splits_stays_open() {
    let mut sketch = walk_sketch();
    sketch.push(("X", line([2.0, -1.0], [2.0, 1.0])));
    let (result, edges) = walk_case(&sketch);
    assert!(!result.unwrap());
    assert_eq!(edges.len(), 1);
}

#[test]
fn a_walk_that_reaches_a_dead_end_stays_open() {
    let sketch = vec![
        ("T", line([4.0, 2.0], [0.0, 2.0])),
        ("L", line([0.0, 2.0], [0.0, 0.0])),
    ];
    let (result, edges) = walk_case(&sketch);
    assert!(!result.unwrap());
    assert_eq!(edges.len(), 1);
}

#[test]
fn a_walk_around_an_inner_circle_stays_open() {
    let mut sketch = walk_sketch();
    sketch.push((
        "hole",
        json!({"kind":"circle","center":{"u":2.0,"v":1.0},"radius":0.5}),
    ));
    let (result, edges) = walk_case(&sketch);
    assert!(!result.unwrap());
    assert_eq!(edges.len(), 1);
}

#[test]
fn a_walk_that_a_closed_curve_crosses_stays_open() {
    let mut sketch = walk_sketch();
    sketch.push((
        "crossing",
        json!({"kind":"circle","center":{"u":4.2,"v":1.0},"radius":0.5}),
    ));
    let (result, edges) = walk_case(&sketch);
    assert!(!result.unwrap());
    assert_eq!(edges.len(), 1);
}

#[test]
fn a_walk_splits_a_closing_line_at_the_listed_interval_endpoints() {
    let sketch = vec![
        ("A", line([-1.0, 0.0], [5.0, 0.0])),
        ("B", line([4.0, 0.0], [4.0, 2.0])),
        ("C", line([4.0, 2.0], [0.0, 2.0])),
        ("D", line([0.0, 3.0], [0.0, -1.0])),
    ];
    let mut bottom = walked("A", [-1.0, 0.0], [5.0, 0.0]);
    bottom.trim_line([1.0 / 6.0, 5.0 / 6.0]);
    let mut edges = vec![
        bottom,
        walked("B", [4.0, 0.0], [4.0, 2.0]),
        walked("C", [4.0, 2.0], [0.0, 2.0]),
    ];
    assert!(walk_boundary(
        &mut edges,
        &trim_sketch(&sketch),
        &BTreeMap::new(),
        &mut Recovery::default().budget
    )
    .unwrap());
    assert_eq!(edges.len(), 4);
    assert_eq!(edges[0].range, [1.0 / 6.0, 5.0 / 6.0]);
    assert_eq!(edges[3].range, [0.25, 0.75]);
    assert!(region(edges).unwrap().holes.is_empty());
}

#[test]
fn an_interior_tree_attached_once_does_not_partition_the_walked_face() {
    let mut sketch = walk_sketch();
    sketch.push(("stem", line([2.0, 2.0], [2.0, 1.0])));
    let (result, edges) = walk_case(&sketch);
    assert!(result.unwrap());
    assert!(region(edges).unwrap().holes.is_empty());
}

#[test]
fn an_interior_line_attached_twice_partitions_the_walked_face() {
    let mut sketch = walk_sketch();
    sketch.push(("divider", line([2.0, 2.0], [2.0, 0.0])));
    let (result, _) = walk_case(&sketch);
    assert!(!result.unwrap());
}

#[test]
fn an_interior_line_cycle_stays_unresolved() {
    let mut sketch = walk_sketch();
    sketch.extend([
        ("P", line([1.0, 0.5], [3.0, 0.5])),
        ("Q", line([3.0, 0.5], [2.0, 1.5])),
        ("S", line([2.0, 1.5], [1.0, 0.5])),
    ]);
    let (result, _) = walk_case(&sketch);
    assert!(!result.unwrap());
}

#[test]
fn a_circle_through_split_vertices_partitions_the_walked_face() {
    let mut sketch = walk_sketch();
    sketch.extend([
        (
            "circle",
            json!({"kind":"circle","center":{"u":2.0,"v":2.5},"radius":2.5}),
        ),
        ("west", line([-1.0, 1.0], [0.0, 1.0])),
        ("east", line([5.0, 1.0], [4.0, 1.0])),
        ("south", line([2.0, -1.0], [2.0, 0.0])),
    ]);
    let (result, edges) = walk_case(&sketch);
    assert!(!result.unwrap());
    assert_eq!(edges.len(), 1);
}

#[test]
fn an_arc_between_two_points_of_the_listed_edge_decides_by_its_side() {
    use std::f64::consts::{PI, TAU};
    for (from, to, closes) in [(PI, TAU, false), (0.0, PI, true)] {
        let mut sketch = walk_sketch();
        sketch.push((
            "arc",
            json!({"kind":"arc","center":{"u":2.0,"v":2.0},"radius":1.0,
                "start_angle":from,"end_angle":to}),
        ));
        let (result, edges) = walk_case(&sketch);
        assert_eq!(result.unwrap(), closes);
        assert_eq!(edges.len(), if closes { 4 } else { 1 });
    }
}
