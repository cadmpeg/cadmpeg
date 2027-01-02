// SPDX-License-Identifier: Apache-2.0
//! The shape that is written for the faces and the edges of a neutral body.

use std::io::{Cursor, Read};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::geometry::analytic::{ConeSurface, ParabolaCurve, SphereSurface, TorusSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::ProceduralCurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, PositiveLength};
use cadmpeg_ir::topology::{EdgeCarrier, Point, Sense};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use crate::loss::FreecadLossCode;
use crate::{plan_brep_file, FcstdCodec};

pub(super) fn archive_of(ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(ir, None))
        .expect("the body is written")
        .write_to(&mut bytes)
        .expect("the archive is written");
    bytes
}

fn shape_text(ir: &CadIr) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive_of(ir))).expect("an archive");
    let mut text = String::new();
    archive
        .by_name("Body0.brp")
        .expect("the shape")
        .read_to_string(&mut text)
        .expect("text");
    text
}

fn decode_written(ir: &CadIr) -> CadIr {
    FcstdCodec
        .decode(&mut Cursor::new(archive_of(ir)), &DecodeOptions::default())
        .expect("the archive reads back")
        .ir()
        .clone()
}

pub(super) fn read_back(ir: &CadIr) -> Topology {
    let topology = decode_written(ir).geometry;
    assert_eq!(topology.bodies.len(), 1);
    topology
}

#[test]
fn faces_sharing_a_surface_emit_one_surface_record() {
    let mut ir = solid_cylinder();
    let original_faces = ir.geometry.faces.len();
    let planes: Vec<usize> = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .filter(|(_, face)| {
            ir.geometry
                .surfaces
                .iter()
                .find(|s| s.id == face.surface)
                .is_some_and(|s| {
                    matches!(s.geometry.solved(), Some(SolvedSurfaceGeometry::Plane(_)))
                })
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(planes.len(), 2, "solid_cylinder should have two planes");
    let shared_surface = ir.geometry.faces[planes[0]].surface.clone();
    ir.geometry.faces[planes[1]].surface = shared_surface;
    let mut zip = zip::ZipArchive::new(Cursor::new(archive_of(&ir))).expect("read written zip");
    let brp_name = (0..zip.len())
        .find_map(|index| {
            let name = zip.by_index(index).ok()?.name().ok()?.into_owned();
            std::path::Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("brp"))
                .then_some(name)
        })
        .expect("written .brp entry");
    let mut text = String::new();
    zip.by_name(&brp_name)
        .expect("open .brp")
        .read_to_string(&mut text)
        .expect("read .brp text");
    let count: usize = text
        .lines()
        .find_map(|line| line.strip_prefix("Surfaces "))
        .expect("Surfaces header")
        .parse()
        .expect("Surfaces count");
    assert_eq!(
        count,
        original_faces - 1,
        "shared surface must be written once; got {count} for {original_faces} faces"
    );
}

#[test]
fn a_transparency_is_written_as_a_whole_percentage() {
    let mut ir = solid_cylinder();
    let color = |alpha| cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, alpha).unwrap();
    for (opacity, read) in [(0.9, 0.9), (128.0 / 255.0, 0.5)] {
        ir.geometry.bodies[0].color = Some(color(opacity));
        let decoded = decode_written(&ir);
        let shown = DisplayIndex::of(&decoded)
            .color(&decoded.geometry.bodies[0].id)
            .unwrap();
        assert_eq!((shown.r(), shown.g(), shown.b()), (1.0, 0.0, 0.0));
        assert!((shown.a() - read).abs() < f64::from(f32::EPSILON));
    }
}

#[test]
fn a_suppressed_component_is_omitted() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition};
    use cadmpeg_ir::ExternalDocument;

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
            .any(|occurrence| occurrence.name.as_deref() == Some("fcstd:native:object#Product1"))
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
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let written = crate::writer::synthesis::plan_every_body(&ctx, EncodeInput::new(&ir, None))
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
    for face in &mut ir.geometry.faces {
        face.name = None;
    }
    let mut bytes = Vec::new();
    let report = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the other faces are written")
        .write_to(&mut bytes)
        .expect("the archive is written");
    let omitted = |face: &cadmpeg_ir::topology::Face| {
        report.losses.iter().any(|loss| {
            loss.code.local_code() == "writer.record-omitted"
                && loss.message.contains(face.id.as_str())
        })
    };
    let left_out = ir.geometry.faces.iter().filter(|face| omitted(face));
    assert_eq!(left_out.count(), 2, "{:#?}", report.losses);
    let read = read_back(&ir);
    assert_eq!(read.faces.len(), 1);
    assert_eq!(read.edges.len(), 1);
    assert_ne!(read.bodies[0].kind, BodyKind::Solid);
}

#[test]
fn a_partial_face_is_left_out_of_its_body_and_a_wire_edge_stays() {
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
    ir.geometry.edges.push(wire);
    let plan = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the other faces are written");
    let charged =
        cadmpeg_test_support::losses::charged_local(&plan.report().losses, "face.partial");
    assert!(charged.iter().any(|message| message.contains(&partial)));
    let read = read_back(&ir);
    assert_eq!(read.faces.len(), ir.geometry.faces.len() - 1);
    assert_eq!(read.edges.len(), ir.geometry.edges.len());
    let members = read.shells.iter().map(|shell| shell.members.len());
    assert_eq!(members.sum::<usize>(), 1);
    assert_ne!(read.bodies[0].kind, BodyKind::Solid);
}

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
fn a_face_that_is_left_out_is_named_once() {
    let elliptical = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        CYLINDER_RADIUS,
        0.5,
        0.1,
    );
    let surface = SolvedSurfaceGeometry::Cone(elliptical.expect("a cone"));
    let ir = barrel(surface, Sense::Forward);
    let mut faces = ir.geometry.faces.iter();
    let side = faces.find(|f| f.name.as_deref() == Some("side"));
    let side = side.expect("the side").id.as_str();
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None));
    let plan = plan.expect("the other faces are written");
    let losses = plan.report().losses.iter();
    let named = losses.filter(|loss| loss.message.contains(side));
    let named = named.map(|loss| (loss.code.local_code(), loss.message.as_str()));
    let named = named.collect::<Vec<_>>();
    assert!(
        matches!(named[..], [("writer.record-omitted", _)]),
        "{named:?}"
    );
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
fn an_open_edge_without_an_interval_has_the_one_between_its_ends() {
    let stated = solid_cylinder();
    let mut bare = stated.clone();
    let seam = (bare.geometry.edges.iter_mut())
        .find(|edge| edge.carrier.param_range().is_some())
        .expect("the seam");
    let id = seam.id.clone();
    seam.carrier = EdgeCarrier::unbounded(seam.carrier.curve().cloned());
    assert_eq!(read_back(&bare), read_back(&stated));
    let plan = FcstdCodec
        .plan(EncodeInput::new(&bare, None))
        .expect("the body is written");
    assert!(plan.report().losses.iter().any(|loss| {
        loss.message
            == format!("FCStd export derives the interval of edge {id} from its end vertices")
    }));

    let end = bare.geometry.edges.iter().find(|edge| edge.id == id);
    let end = end
        .and_then(|edge| edge.ends.as_ref())
        .expect("its ends")
        .end
        .clone();
    let vertex = (bare.geometry.vertices.iter())
        .find(|vertex| vertex.id == end)
        .expect("its last vertex");
    let point = (bare.geometry.points.iter_mut())
        .find(|point| point.id == vertex.point)
        .expect("its last point");
    let mut beside = point.position().get();
    beside.x += CYLINDER_RADIUS;
    let beside = FinitePoint3::new(beside).expect("a finite point");
    *point = Point::new(point.id.clone(), beside, None);
    assert_eq!(
        read_back(&bare).faces.len(),
        stated.geometry.faces.len() - 1
    );
}

#[test]
fn a_small_gap_at_a_corner_becomes_its_tolerance() {
    for (gap, covered) in [(1e-3, true), (0.5, false)] {
        let mut ir = solid_cylinder();
        let point = &mut ir.geometry.points[0];
        let mut beside = point.position().get();
        beside.x += gap;
        let beside = FinitePoint3::new(beside).expect("a finite point");
        *point = Point::new(point.id.clone(), beside, None);
        // A vertex is `Ve`, then a line that starts with its tolerance.
        let text = shape_text(&ir);
        let widest = (text.split("Ve\n").skip(1))
            .filter_map(|vertex| vertex.split_whitespace().next()?.parse::<f64>().ok())
            .fold(0.0, f64::max);
        assert_eq!(widest >= gap, covered, "{gap}: {widest}");
        assert!(widest <= 2.0 * gap, "{gap}: {widest}");
    }
}

#[test]
fn a_wider_tolerance_is_reported_with_the_one_that_it_replaces() {
    let widened = |stated: Option<f64>| {
        let mut ir = solid_cylinder();
        let vertex = &mut ir.geometry.vertices[0];
        vertex.tolerance = stated.and_then(PositiveLength::new);
        let (id, at) = (vertex.id.clone(), vertex.point.clone());
        let point = (ir.geometry.points.iter_mut())
            .find(|point| point.id == at)
            .expect("its point");
        let mut beside = point.position().get();
        beside.x += 1e-3;
        let beside = FinitePoint3::new(beside).expect("a finite point");
        *point = Point::new(at, beside, None);
        let code = FreecadLossCode::WriterToleranceWidened.note("").code;
        let synthesis = (FcstdCodec.plan(EncodeInput::new(&ir, None)))
            .expect("the body is written")
            .report()
            .losses
            .clone();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
        let brep = plan_brep_file(&ctx, EncodeInput::new(&ir, None)).expect("the shape is written");
        let reports = [synthesis, brep.losses].map(|losses| {
            (losses.into_iter())
                .filter(|loss| loss.code == code)
                .map(|loss| loss.message)
                .collect::<Vec<_>>()
        });
        (id, reports)
    };
    let (id, reports) = widened(Some(1e-9));
    let named = format!("the tolerance of vertex {id} is widened from 1e-9 mm to ");
    for report in reports {
        assert!(
            report.iter().any(|text| text.starts_with(&named)),
            "{report:?}"
        );
    }
    let (_, reports) = widened(None);
    for report in reports {
        assert!(
            matches!(&report[..], [text] if text.contains("without their own tolerance")),
            "{report:?}"
        );
    }
    let (_, reports) = widened(Some(0.1));
    for report in reports {
        assert!(
            report.iter().all(|text| !text.contains(" vertex ")),
            "{report:?}"
        );
    }
}

#[test]
fn a_small_number_is_written_with_an_exponent() {
    let mut ir = solid_cylinder();
    for point in &mut ir.geometry.points {
        let mut near = point.position().get();
        near.y += 1.234_567_890_123_456_7e-17;
        let near = FinitePoint3::new(near).expect("a finite point");
        *point = Point::new(point.id.clone(), near, None);
    }
    let text = shape_text(&ir);
    assert!(text.contains("e-17"), "{text}");
    let longest = text.split_whitespace().map(str::len).max();
    assert!(longest <= Some(24), "{longest:?}");
}

#[test]
fn a_parabola_edge_keeps_its_extent() {
    let focal_distance = 2.0;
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
