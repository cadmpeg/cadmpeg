// SPDX-License-Identifier: Apache-2.0
//! The shape that is written for the faces and the edges of a neutral body.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::{ParabolaCurve, SphereSurface, TorusSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::ProceduralCurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, Sense};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use crate::FcstdCodec;

fn read_back(ir: &CadIr) -> Topology {
    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(ir, None))
        .expect("the body is written")
        .write_to(&mut bytes)
        .expect("the archive is written");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the archive reads back");
    let topology = decoded.ir().geometry.clone();
    assert_eq!(topology.bodies.len(), 1);
    topology
}

/// A percentage is a whole number, so the other colours and flags of the
/// document read back with it.
#[test]
fn a_transparency_is_written_as_a_whole_percentage() {
    let mut ir = solid_cylinder();
    let color = |alpha| cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, alpha).unwrap();
    for (opacity, read) in [(0.9, 0.9), (128.0 / 255.0, 0.5)] {
        ir.geometry.bodies[0].color = Some(color(opacity));
        let shown = read_back(&ir).bodies[0].color.unwrap();
        assert_eq!((shown.r(), shown.g(), shown.b()), (1.0, 0.0, 0.0));
        assert!((shown.a() - read).abs() < f64::from(f32::EPSILON));
    }
}

/// A component that is out of the product is not placed, and its body is not
/// an object of the document.
#[test]
fn a_suppressed_component_is_omitted() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition};

    let mut ir = solid_cylinder();
    let bodies = vec![ir.geometry.bodies[0].id.clone()];
    let part = cadmpeg_test_support::assembly::part_definition("test:model:product#part", bodies);
    let occurrence = Occurrence::new(
        OccurrenceId::mint("test:model:occurrence#part").unwrap(),
        part.id.clone(),
        None,
    );
    let mut root = ProductDefinition::root(
        ProductDefinitionId::mint("test:model:product#root").unwrap(),
        ExternalDocument::default(),
    );
    root.occurrences.push(occurrence.id.clone());
    ir.model.product_definitions = vec![root, part];
    ir.model.occurrences = vec![occurrence];
    let write = |ir: &CadIr| {
        let mut bytes = Vec::new();
        let plan = FcstdCodec.plan(EncodeInput::new(ir, None)).unwrap();
        let report = plan.write_to(&mut bytes).unwrap();
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        (decoded.ir().clone(), report)
    };
    let places = |ir: &CadIr| {
        ir.model
            .occurrences
            .iter()
            .any(|occurrence| occurrence.name.as_deref() == Some("fcstd:native:object#Occurrence0"))
    };
    let (placed, _) = write(&ir);
    assert!(places(&placed));
    ir.model.occurrences[0].suppressed = Some(true);
    let (omitted, report) = write(&ir);
    assert!(!places(&omitted));
    assert!(omitted.geometry.bodies.is_empty());
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.message.contains("it is suppressed")));

    // What it lacks says nothing about the document that is written.
    let face = &mut ir.geometry.faces[0];
    face.loops = cadmpeg_ir::topology::FaceLoops::PartialUnspecified {
        loops: face.loops.stated().cloned().collect(),
    };
    let written = crate::writer::synthesis::plan_every_body(EncodeInput::new(&ir, None))
        .expect("no body that is written lacks a face");
    assert!(written
        .losses
        .iter()
        .all(|loss| !["face.partial", "solid.partial"].contains(&loss.code.local_code())));
}

/// The outer shell holds a wire edge alone, so the void shell bounds no solid.
#[test]
fn a_void_shell_without_the_faces_of_its_outer_shell_is_no_solid() {
    use cadmpeg_ir::topology::{BodyKind, Shell, ShellMember};

    let mut ir = solid_cylinder();
    let region = &mut ir.geometry.regions[0];
    let mut outer = Shell::new(
        "test:model:shell#outer".try_into().expect("a shell id"),
        region.id.clone(),
    );
    let void = ir.geometry.shells[0].id.clone();
    region.set_shells(vec![outer.id.clone(), void]);
    let mut wire = ir.geometry.edges[0].clone();
    wire.id = "test:model:edge#wire".try_into().expect("an edge id");
    outer.members.push(ShellMember::WireEdge {
        id: wire.id.clone(),
    });
    ir.geometry.edges.push(wire);
    ir.geometry.shells.push(outer);
    let read = read_back(&ir);
    assert_eq!(read.faces.len(), ir.geometry.faces.len());
    assert_ne!(read.bodies[0].kind, BodyKind::Solid);
}

/// The side and the upper cap share a circle, so a circle without a carrier
/// leaves the lower cap alone.
#[test]
fn a_body_with_an_edge_without_a_carrier_keeps_its_other_faces() {
    use cadmpeg_ir::topology::BodyKind;

    let mut ir = solid_cylinder();
    let circle = ir
        .geometry
        .curves
        .iter_mut()
        .rfind(|curve| {
            matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Circle(_))
            )
        })
        .expect("a rim");
    circle.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    let mut bytes = Vec::new();
    let report = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the other faces are written")
        .write_to(&mut bytes)
        .expect("the archive is written");
    let omitted = |face: &cadmpeg_ir::topology::Face| {
        report.losses.iter().any(|loss| {
            loss.message.contains(face.id.as_str()) && loss.message.contains("edge curve family")
        })
    };
    assert_eq!(
        ir.geometry
            .faces
            .iter()
            .filter(|face| omitted(face))
            .count(),
        2
    );
    let read = read_back(&ir);
    assert_eq!(read.faces.len(), 1);
    assert_eq!(read.edges.len(), 1);
    assert_ne!(read.bodies[0].kind, BodyKind::Solid);
}

#[test]
fn a_partial_face_and_a_wire_edge_are_left_out_of_their_body() {
    use cadmpeg_ir::topology::{BodyKind, FaceLoops, ShellMember};

    let mut ir = solid_cylinder();
    let face = &mut ir.geometry.faces[0];
    face.loops = FaceLoops::PartialUnspecified {
        loops: face.loops.stated().cloned().collect(),
    };
    let partial = face.id.to_string();
    let mut wire = ir.geometry.edges[0].clone();
    wire.id = "test:model:edge#wire".try_into().expect("an edge id");
    ir.geometry.shells[0].members.push(ShellMember::WireEdge {
        id: wire.id.clone(),
    });
    let named = [partial, wire.id.to_string()];
    ir.geometry.edges.push(wire);
    let mut bytes = Vec::new();
    let report = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the other faces are written")
        .write_to(&mut bytes)
        .expect("the archive is written");
    for (id, code) in named.iter().zip(["face.partial", "writer.record-omitted"]) {
        assert!(
            report
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == code && loss.message.contains(id.as_str())),
            "{id}: {:#?}",
            report.losses
        );
    }
    let read = read_back(&ir);
    assert_eq!(read.faces.len(), ir.geometry.faces.len() - 1);
    assert_ne!(read.bodies[0].kind, BodyKind::Solid);
}

/// The cylinder solid with its side bulged onto `surface` through both circles.
fn barrel(surface: SolvedSurfaceGeometry, sense: Sense) -> CadIr {
    let mut ir = solid_cylinder();
    let side = ir
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.name.as_deref() == Some("side"))
        .expect("the side");
    side.sense = sense;
    let id = side.surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == id)
        .expect("the side's surface")
        .geometry = SurfaceGeometry::Solved(surface);
    ir
}

#[test]
fn a_face_on_a_signed_sphere_or_torus_is_written_on_the_positive_one_with_the_same_outside() {
    let center = Point3::new(0.0, 0.0, CYLINDER_HEIGHT / 2.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let radius = CYLINDER_RADIUS.hypot(CYLINDER_HEIGHT / 2.0);
    let sphere = |radius| {
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(center, axis, reference, radius).expect("a sphere"),
        )
    };
    let major = CYLINDER_RADIUS / 2.0;
    let minor = (CYLINDER_RADIUS - major).hypot(CYLINDER_HEIGHT / 2.0);
    let torus = |minor, reversed| {
        let torus = TorusSurface::try_new(center, axis, reference, major, minor).expect("a torus");
        SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
            torus.center(),
            *torus.frame(),
            torus.major_radius(),
            torus.minor_radius(),
            reversed,
        ))
    };
    for (signed, sense, positive) in [
        (sphere(-radius), Sense::Reversed, sphere(radius)),
        (torus(minor, true), Sense::Reversed, torus(minor, false)),
        (torus(-minor, true), Sense::Reversed, torus(minor, false)),
        (torus(-minor, false), Sense::Forward, torus(minor, false)),
    ] {
        let read = read_back(&barrel(signed.clone(), sense));
        assert!(read
            .surfaces
            .iter()
            .any(|surface| surface.geometry.solved() == Some(&positive)));
        assert_eq!(
            read,
            read_back(&barrel(positive, Sense::Forward)),
            "{signed:?}"
        );
    }
}

#[test]
fn an_edge_on_a_constructed_curve_is_written_on_its_solved_curve() {
    let solved = solid_cylinder();
    let mut constructed = solid_cylinder();
    for (index, curve) in constructed.geometry.curves.iter_mut().enumerate() {
        let CurveGeometry::Solved(cache) = curve.geometry.clone() else {
            panic!("the cylinder states solved curves");
        };
        let construction = ProceduralCurveId::mint(format!("test:model:procedural-curve#{index}"))
            .expect("identity grammar");
        constructed
            .geometry
            .procedural_curves
            .push(ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::Exact { cache: None },
            ));
        curve.geometry = CurveGeometry::Procedural {
            construction,
            cache: Some(cache),
        };
    }
    assert_eq!(read_back(&constructed), read_back(&solved));
}

#[test]
fn a_parabola_edge_keeps_its_extent() {
    let focal_distance = 2.0;
    // The parabola passes the ends of the seam where `2ft` is half the height.
    let reach = CYLINDER_HEIGHT / (4.0 * focal_distance);
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(
            Point3::new(
                CYLINDER_RADIUS + focal_distance * reach * reach,
                0.0,
                CYLINDER_HEIGHT / 2.0,
            ),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            focal_distance,
        )
        .expect("a parabola"),
    ));
    let mut ir = solid_cylinder();
    let seam = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.carrier.param_range().is_some())
        .expect("the seam");
    let id = seam.carrier.curve().expect("the seam's curve").clone();
    seam.carrier = EdgeCarrier::new(Some(id.clone()), Some([-reach, reach])).expect("a range");
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == id)
        .expect("the seam's curve")
        .geometry = geometry.clone();

    let read = read_back(&ir);
    let curve = read
        .curves
        .iter()
        .find(|curve| curve.geometry == geometry)
        .expect("the parabola");
    let edge = read
        .edges
        .iter()
        .find(|edge| edge.carrier.curve() == Some(&curve.id))
        .expect("the parabola's edge");
    let range = edge.carrier.param_range().expect("a range").get();
    assert!(
        (range[0] + reach).abs() < 1e-12 && (range[1] - reach).abs() < 1e-12,
        "{range:?}"
    );
}

#[test]
fn a_control_character_that_a_name_loses_is_reported() {
    let mut ir = solid_cylinder();
    let mut export = |name: &str| {
        ir.geometry.bodies[0].name = Some(name.to_owned());
        FcstdCodec
            .plan(EncodeInput::new(&ir, None))
            .expect("the body is written")
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains("control characters in Body0.Label"))
            .count()
    };
    assert_eq!(export("A\tB"), 0);
    assert_eq!(export("A\u{1}B"), 1);
}
