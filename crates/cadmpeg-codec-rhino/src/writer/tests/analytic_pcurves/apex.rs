// SPDX-License-Identifier: Apache-2.0
//! Cone sectors that reach the apex, written with a singular apex trim.

use super::*;

/// The apex of the test cone.
fn apex() -> Point3 {
    Point3::new(0.0, 0.0, -RADIUS / Support::cone().slope)
}

/// A sector of `support` with `sense` between `angles`, from its arc at
/// height zero to the apex of the test cone: the line up from the apex to
/// the arc's end, the arc back, and the line down from the arc's start to
/// the apex, counterclockwise about the outward normal, or clockwise on a
/// reversed face. Its loop starts at the coedge `first` of the three.
fn cone_sector(support: Support, sense: Sense, angles: [f64; 2], first: usize) -> CadIr {
    let cone = Support::cone();
    let [start, end] = angles;
    let mut ir = sheet(support, sense);
    vertex(&mut ir, "apex", apex());
    vertex(&mut ir, "start", cone.at(start, 0.0));
    vertex(&mut ir, "end", cone.at(end, 0.0));
    let (rise, rise_range) = line(apex(), cone.at(end, 0.0));
    edge(&mut ir, "rise", rise, rise_range, ("apex", "end"));
    edge(
        &mut ir,
        "arc",
        arc(cone, 0.0),
        [start, end],
        ("start", "end"),
    );
    let (fall, fall_range) = line(cone.at(start, 0.0), apex());
    edge(&mut ir, "fall", fall, fall_range, ("start", "apex"));
    let mut uses = vec![
        ("rise", Sense::Forward),
        ("arc", Sense::Reversed),
        ("fall", Sense::Forward),
    ];
    uses.rotate_left(first);
    if sense == Sense::Reversed {
        uses.reverse();
        for (_, use_sense) in &mut uses {
            *use_sense = match use_sense {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            };
        }
    }
    for (key, use_sense) in &uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "sector"),
            edge: id::<EdgeId>("edge", key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense: *use_sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "sector"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                uses.iter()
                    .map(|(key, _)| id::<CoedgeId>("coedge", key))
                    .collect(),
                Vec::new(),
            )
            .expect("a ring"),
        ),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "sector")]);
    ir.finalize();
    ir
}

/// The quarter sector of the test cone from angle zero, listed from its
/// line up from the apex.
fn quarter_sector() -> CadIr {
    cone_sector(Support::cone(), Sense::Forward, [0.0, FRAC_PI_2], 0)
}

/// Asserts that the test face is written, reads back with the measured
/// geometry of the source, and is charged its apex trim at the vertex
/// `test:band:vertex#apex`.
fn assert_apex_trimmed(label: &str, ir: &CadIr) {
    assert_round_trip(label, ir);
    let (_, losses) = written(ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    let added = "face test:band:face#band of ";
    let trim = "is written with the singular trim test:band:edge#band.apex at its apex vertex \
                test:band:vertex#apex";
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with(&code) && loss.contains(added) && loss.contains(trim)),
        "{label}: {losses:#?}"
    );
}

fn assert_apex_kept_out(label: &str, ir: &CadIr) {
    assert_kept_out(
        label,
        ir,
        &format!("{KEPT_OUT}surface test:band:surface#band: {UNCOVERED}"),
    );
    let (_, losses) = written(ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{label}: {losses:#?}"
    );
}

#[test]
fn a_cone_sector_is_written_with_an_apex_trim() {
    assert_apex_trimmed("quarter sector", &quarter_sector());
}

/// A sector whose loop meets at the apex between its second and third
/// coedges, or between its first and second, is written as one listed from
/// its line up.
#[test]
fn a_cone_sector_listed_from_any_coedge_is_written_with_an_apex_trim() {
    for first in [1, 2] {
        assert_apex_trimmed(
            &format!("sector from coedge {first}"),
            &cone_sector(Support::cone(), Sense::Forward, [0.0, FRAC_PI_2], first),
        );
    }
}

#[test]
fn a_cone_sector_across_the_seam_is_written_with_an_apex_trim() {
    assert_apex_trimmed(
        "sector across the seam",
        &cone_sector(
            Support::cone(),
            Sense::Forward,
            [3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2],
            0,
        ),
    );
}

/// A sector whose normal points to the axis, as a drill point states it.
#[test]
fn a_reversed_cone_sector_is_written_with_an_apex_trim() {
    assert_apex_trimmed(
        "reversed sector",
        &cone_sector(Support::cone(), Sense::Reversed, [0.0, PI], 0),
    );
}

/// A sector whose lines meet at a vertex off the apex beyond the joint
/// tolerance keeps its loss, though each line lies within its own edge
/// tolerance of the cone.
#[test]
fn a_cone_sector_whose_lines_meet_off_the_apex_keeps_its_loss() {
    let mut ir = quarter_sector();
    let off = Point3::new(1.0e-3, 0.0, apex().z);
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "apex") {
            point.set_position(FinitePoint3::new(off).expect("a point"));
        }
    }
    let cone = Support::cone();
    let (rise, rise_range) = line(off, cone.at(FRAC_PI_2, 0.0));
    let (fall, fall_range) = line(cone.at(0.0, 0.0), off);
    for (key, curve, range) in [("rise", rise, rise_range), ("fall", fall, fall_range)] {
        for record in &mut ir.geometry.curves {
            if record.id == id::<CurveId>("curve", key) {
                record.geometry = CurveGeometry::Solved(curve.clone());
            }
        }
        for record in &mut ir.geometry.edges {
            if record.id == id::<EdgeId>("edge", key) {
                record.carrier = EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
                    .expect("a bounded edge");
                record.tolerance =
                    Some(cadmpeg_ir::scalar::PositiveLength::new(1.0e-2).expect("a tolerance"));
            }
        }
    }
    assert_apex_kept_out("lines off the apex", &ir);
}

/// A sector with a hole keeps its loss: the apex trim closes only a face of
/// one loop.
#[test]
fn a_cone_sector_with_a_hole_keeps_its_loss() {
    let mut ir = quarter_sector();
    add_rectangle(
        &mut ir,
        Support::cone(),
        &Rectangle {
            key: "hole",
            angles: [PI / 8.0, 3.0 * PI / 8.0],
            heights: [-10.0, -5.0],
            clockwise: true,
            chord: false,
        },
    );
    ir.finalize();
    assert_apex_kept_out("sector with a hole", &ir);
}

/// On an elliptic cone the sector's arc is an ellipse, which is no
/// parameter line, so the face keeps its loss.
#[test]
fn a_cone_sector_on_an_elliptic_cone_keeps_its_loss() {
    let elliptic = Support {
        ratio: 0.5,
        ..Support::cone()
    };
    let mut ir = cone_sector(elliptic, Sense::Forward, [0.0, FRAC_PI_2], 0);
    let end = Point3::new(0.0, 0.5 * RADIUS, 0.0);
    let (rise, rise_range) = line(apex(), end);
    let ellipse = SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS,
            0.5 * RADIUS,
        )
        .expect("an ellipse"),
    );
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "end") {
            point.set_position(FinitePoint3::new(end).expect("a point"));
        }
    }
    for (key, curve, range) in [
        ("rise", rise, rise_range),
        ("arc", ellipse, [0.0, FRAC_PI_2]),
    ] {
        for record in &mut ir.geometry.curves {
            if record.id == id::<CurveId>("curve", key) {
                record.geometry = CurveGeometry::Solved(curve.clone());
            }
        }
        for record in &mut ir.geometry.edges {
            if record.id == id::<EdgeId>("edge", key) {
                record.carrier = EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
                    .expect("a bounded edge");
            }
        }
    }
    assert_apex_kept_out("elliptic sector", &ir);
}

/// A sector whose arc is a NURBS curve has no parameter line for it, so the
/// face keeps its loss, though the curve is a circle on the cone.
#[test]
fn a_cone_sector_whose_arc_is_a_nurbs_curve_keeps_its_loss() {
    let mut ir = quarter_sector();
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == id::<CurveId>("curve", "arc"))
        .expect("the arc curve");
    curve.geometry = CurveGeometry::Solved(cone_cut(0.0, 0.0, 1, [0.0, FRAC_PI_2]));
    assert_apex_kept_out("NURBS arc", &ir);
}

/// A loop whose lines meet at the apex on one generator closes without an
/// apex trim, and gets none.
#[test]
fn a_loop_that_meets_at_the_apex_on_one_generator_gets_no_apex_trim() {
    let cone = Support::cone();
    let low = -10.0;
    let mut ir = sheet(cone, Sense::Forward);
    vertex(&mut ir, "apex", apex());
    for (key, angle, z) in [
        ("a", 0.0, 0.0),
        ("b", FRAC_PI_2, 0.0),
        ("c", FRAC_PI_2, low),
        ("d", 0.0, low),
    ] {
        vertex(&mut ir, key, cone.at(angle, z));
    }
    let (rise, rise_range) = line(apex(), cone.at(0.0, 0.0));
    edge(&mut ir, "rise", rise, rise_range, ("apex", "a"));
    edge(&mut ir, "top", arc(cone, 0.0), [0.0, FRAC_PI_2], ("a", "b"));
    let (down, down_range) = line(cone.at(FRAC_PI_2, 0.0), cone.at(FRAC_PI_2, low));
    edge(&mut ir, "down", down, down_range, ("b", "c"));
    edge(
        &mut ir,
        "bottom",
        arc(cone, low),
        [0.0, FRAC_PI_2],
        ("d", "c"),
    );
    let (fall, fall_range) = line(cone.at(0.0, low), apex());
    edge(&mut ir, "fall", fall, fall_range, ("d", "apex"));
    let uses = [
        ("rise", Sense::Forward),
        ("top", Sense::Forward),
        ("down", Sense::Forward),
        ("bottom", Sense::Reversed),
        ("fall", Sense::Forward),
    ];
    for (key, sense) in uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "slit"),
            edge: id::<EdgeId>("edge", key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "slit"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                uses.map(|(key, _)| id::<CoedgeId>("coedge", key)).to_vec(),
                Vec::new(),
            )
            .expect("a ring"),
        ),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "slit")]);
    ir.finalize();
    let (decoded, losses) = written(&ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
}

/// A sector whose line down ends at one vertex record at the apex and
/// whose line up starts at another keeps its loss.
#[test]
fn a_cone_sector_whose_lines_meet_at_two_apex_vertices_keeps_its_loss() {
    let mut ir = quarter_sector();
    vertex(&mut ir, "twin", apex());
    let fall = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == id::<EdgeId>("edge", "fall"))
        .expect("the line down");
    fall.ends = Some(EdgeEnds::new(id("vertex", "start"), id("vertex", "twin")));
    ir.finalize();
    assert_apex_kept_out("two apex vertices", &ir);
}

/// A loop of two sectors on the two sides of one generator, which meets
/// at the apex twice, keeps its loss.
#[test]
fn a_loop_that_meets_at_the_apex_twice_keeps_its_loss() {
    let cone = Support::cone();
    let high = 5.0;
    let mut ir = sheet(cone, Sense::Forward);
    vertex(&mut ir, "apex", apex());
    for (key, angle, z) in [
        ("a", 0.0, 0.0),
        ("b", FRAC_PI_2, 0.0),
        ("c", FRAC_PI_2, high),
        ("d", PI, high),
    ] {
        vertex(&mut ir, key, cone.at(angle, z));
    }
    let (rise, rise_range) = line(apex(), cone.at(FRAC_PI_2, 0.0));
    edge(&mut ir, "rise", rise, rise_range, ("apex", "b"));
    edge(
        &mut ir,
        "near",
        arc(cone, 0.0),
        [0.0, FRAC_PI_2],
        ("a", "b"),
    );
    let (fall, fall_range) = line(cone.at(0.0, 0.0), apex());
    edge(&mut ir, "fall", fall, fall_range, ("a", "apex"));
    let (climb, climb_range) = line(apex(), cone.at(PI, high));
    edge(&mut ir, "climb", climb, climb_range, ("apex", "d"));
    edge(&mut ir, "far", arc(cone, high), [FRAC_PI_2, PI], ("c", "d"));
    let (drop, drop_range) = line(cone.at(FRAC_PI_2, high), apex());
    edge(&mut ir, "drop", drop, drop_range, ("c", "apex"));
    let uses = [
        ("rise", Sense::Forward),
        ("near", Sense::Reversed),
        ("fall", Sense::Forward),
        ("climb", Sense::Forward),
        ("far", Sense::Reversed),
        ("drop", Sense::Forward),
    ];
    for (key, sense) in uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "pair"),
            edge: id::<EdgeId>("edge", key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "pair"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                uses.map(|(key, _)| id::<CoedgeId>("coedge", key)).to_vec(),
                Vec::new(),
            )
            .expect("a ring"),
        ),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "pair")]);
    ir.finalize();
    assert_apex_kept_out("two apex meetings", &ir);
}

/// An apex vertex off the apex within the document tolerance, on a face of
/// a smaller tolerance, is written with its apex trim: the singular edge
/// takes the vertex's distance from the apex as its tolerance.
#[test]
fn an_apex_vertex_within_the_document_tolerance_is_written_with_an_apex_trim() {
    let mut ir = quarter_sector();
    ir.tolerances = cadmpeg_ir::units::Tolerances::new(1.0e-3, 1.0e-10).expect("tolerances");
    ir.geometry.faces[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).expect("a tolerance"));
    let off = Point3::new(5.0e-4, 0.0, apex().z);
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "apex") {
            point.set_position(FinitePoint3::new(off).expect("a point"));
        }
    }
    let (decoded, losses) = written(&ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
    assert!(
        !losses.iter().any(|loss| loss.contains("leaves its vertex")),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
}

/// A sector whose two lines run along the axis past the apex, within the
/// document tolerance, keeps its loss: its apex trim would lie inside the
/// written patch.
#[test]
fn a_cone_sector_whose_lines_pass_the_apex_keeps_its_loss() {
    let cone = Support::cone();
    let mut ir = quarter_sector();
    ir.tolerances = cadmpeg_ir::units::Tolerances::new(1.0e-3, 1.0e-10).expect("tolerances");
    let past = Point3::new(0.0, 0.0, apex().z - 5.0e-4);
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "apex") {
            point.set_position(FinitePoint3::new(past).expect("a point"));
        }
    }
    for (key, from, to) in [
        ("rise", past, cone.at(FRAC_PI_2, 0.0)),
        ("fall", cone.at(0.0, 0.0), past),
    ] {
        let (curve, range) = line(from, to);
        for record in &mut ir.geometry.curves {
            if record.id == id::<CurveId>("curve", key) {
                record.geometry = CurveGeometry::Solved(curve.clone());
            }
        }
        for record in &mut ir.geometry.edges {
            if record.id == id::<EdgeId>("edge", key) {
                record.carrier = EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
                    .expect("a bounded edge");
            }
        }
    }
    ir.finalize();
    assert_apex_kept_out("lines past the apex", &ir);
}

/// A sector of a body that the writer omits after its apex trim is added is
/// charged no apex trim.
#[test]
fn an_apex_trim_of_an_omitted_body_is_not_charged() {
    let mut ir = quarter_sector();
    ir.geometry.bodies[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
        ])
        .expect("finite rows"),
    );
    let (decoded, losses) = written(&ir);
    assert!(decoded.geometry.faces.is_empty(), "{losses:#?}");
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
}

/// A taken identity of the apex edge, of its coedge, or of a pcurve of the
/// loop with the apex coedge keeps the sector's loss.
#[test]
fn a_cone_sector_whose_apex_identity_is_taken_keeps_its_loss() {
    let sector = quarter_sector();
    let mut cases = vec![
        (
            "edge".to_owned(),
            renamed(&sector, "edge", "arc", "band.apex"),
        ),
        (
            "coedge".to_owned(),
            with_other_face(&sector, "arc", "band.apex", None),
        ),
    ];
    for key in ["band.apex", "rise", "arc", "fall"] {
        let pcurve = format!("{key}.analytic");
        cases.push((
            format!("pcurve {pcurve}"),
            with_other_face(&sector, "arc", "other", Some(&pcurve)),
        ));
    }
    for (label, ir) in cases {
        assert_apex_kept_out(&format!("taken {label}"), &ir);
    }
}

/// A sector whose loop states a use of its apex vertex keeps its loss: the
/// loop with the apex trim would not state it.
#[test]
fn a_cone_sector_whose_loop_states_a_vertex_use_keeps_its_loss() {
    let mut ir = quarter_sector();
    let sector = ir
        .geometry
        .loops
        .iter_mut()
        .find(|loop_| loop_.id == id::<LoopId>("loop", "sector"))
        .expect("the sector loop");
    sector.boundary = LoopBoundary::Ring(
        LoopRing::new(
            ["rise", "arc", "fall"]
                .map(|key| id::<CoedgeId>("coedge", key))
                .to_vec(),
            vec![cadmpeg_ir::topology::AnchoredVertexUse {
                vertex: id("vertex", "apex"),
                after: id("coedge", "fall"),
                pcurves: Vec::new(),
            }],
        )
        .expect("a ring"),
    );
    assert_apex_kept_out("sector with a vertex use", &ir);
}
