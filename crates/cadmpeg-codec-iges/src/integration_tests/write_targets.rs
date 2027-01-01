// SPDX-License-Identifier: Apache-2.0
//! The semantic writer at each of its five targets: what the written file
//! declares, which entities it holds, and what it reads back as.

use std::collections::BTreeMap;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::analytic::{ConeSurface, DegenerateCurve};
use cadmpeg_ir::geometry::{
    CompositeCurveSegments, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, FaceBoundary, FaceLoops, LoopBoundary, LoopRing,
    Point, Sense,
};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measures_agree;
use cadmpeg_test_support::golden::Harness;
use cadmpeg_test_support::losses::charged;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use crate::test_support::test_curves_and_surfaces::composite_curve_with_join_gap;
use crate::test_support::test_drawing_and_trimming::trimmed_plane_with_inner_loop_file;
use crate::test_support::test_solids_and_structure::{
    explicit_open_shell_file, explicit_tetrahedron_solid_file, explicit_vertex_loop_file,
};
use crate::test_support::test_surface_fixtures::{bounded_plane_file, trimmed_plane_file};
use crate::test_support::{
    assert_valid_model, beside, decode, first_nurbs_surface, nurbs_surface_at, write_at,
};
use crate::IgesVersion;

/// The distance in millimetres within which a read-back point agrees with its
/// source point.
const EPS_ROUND_TRIP_MM: f64 = 1.0e-10;

const LEGACY: [IgesVersion; 2] = [IgesVersion::V4_0, IgesVersion::V5_0];

/// The file written from `ir` at `version`, read back, and the write losses.
#[track_caller]
fn written_and_read(ir: &CadIr, version: IgesVersion) -> (Vec<LossNote>, DecodeResult) {
    let (report, bytes) = write_at(ir, version);
    (report.losses, decode(bytes))
}

/// The committed fixture inputs by file stem.
fn fixtures() -> BTreeMap<String, Vec<u8>> {
    Harness::new(
        env!("CARGO_MANIFEST_DIR"),
        "igs",
        "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-iges golden",
    )
    .fixture_inputs()
    .into_iter()
    .map(|(name, bytes)| (name.trim_end_matches(".igs").to_owned(), bytes))
    .collect()
}

/// The type and form of each entity of `read`.
fn entity_forms(read: &DecodeResult) -> Vec<(i64, i64)> {
    let namespace = read.ir().native.namespace_any("iges");
    namespace
        .and_then(|namespace| namespace.arenas().get("entities"))
        .into_iter()
        .flatten()
        .map(|record| {
            let integer = |name: &str| {
                record
                    .field(name)
                    .and_then(|value| value.as_i64())
                    .unwrap_or_else(|| panic!("an entity states its {name}"))
            };
            (integer("entity_type"), integer("form"))
        })
        .collect()
}

fn holds(read: &DecodeResult, entity_type: i64) -> bool {
    entity_forms(read)
        .iter()
        .any(|(written, _)| *written == entity_type)
}

/// Whether `docs/formats/iges.md` lets a file of `version` hold the type and
/// form.
fn defined(version: IgesVersion, (entity_type, form): (i64, i64)) -> bool {
    match version {
        IgesVersion::V4_0 => {
            !matches!(entity_type, 123 | 141 | 143 | 186 | 190..=198 | 502..=514)
                && (entity_type != 110 || form == 0)
                && (entity_type != 124 || matches!(form, 0 | 1 | 10..=12))
        }
        IgesVersion::V5_0 => !matches!(entity_type, 123 | 186 | 190..=198 | 502..=514),
        IgesVersion::V5_1 | IgesVersion::V5_2 => (entity_type, form) != (514, 2),
        IgesVersion::V5_3 => true,
    }
}

/// Every fixture is written at every target. The file declares the asked
/// version and millimetres, and holds only entities the version defines.
#[test]
fn every_target_declares_its_version_and_holds_only_its_entities() {
    for (name, bytes) in fixtures() {
        let source = decode(bytes);
        for version in IgesVersion::ALL {
            let (_, read) = written_and_read(source.ir(), version);
            let label = format!("{name} at {version:?}");
            let dialects = read.report().dialects().expect("a dialect declaration");
            let declared = dialects.primary().declared();
            assert_eq!(declared["effective_version"], version.name(), "{label}");
            assert_eq!(
                declared["version_flag"],
                version.global_flag().to_string(),
                "{label}"
            );
            let attributes = &read.ir().source.as_ref().expect("source").attributes;
            assert_eq!(attributes["native_units"], "MM", "{label}");
            for entity in entity_forms(&read) {
                assert!(defined(version, entity), "{label}: {entity:?}");
            }
            assert!(
                charged(&read.report().losses, "iges/entity.outside-envelope").is_empty(),
                "{label}: {:#?}",
                read.report().losses
            );
            assert_valid_model(read.ir());
        }
    }
}

/// The body, face and edge counts of `ir`.
fn counts(ir: &CadIr) -> [usize; 3] {
    let geometry = &ir.geometry;
    [
        geometry.bodies.len(),
        geometry.faces.len(),
        geometry.edges.len(),
    ]
}

/// A solid keeps its body, faces, edges and measures at every target. IGES
/// 4.0 and 5.0 hold its faces only, which the reader sews to the solid.
#[test]
fn every_target_reads_a_solid_back_with_its_faces_and_edges() {
    let models = [
        (
            "tetrahedron",
            decode(explicit_tetrahedron_solid_file()).ir().clone(),
            [1, 4, 6],
        ),
        ("cube", unit_cube().expect("the cube"), [1, 6, 12]),
    ];
    for (name, source, expected) in models {
        assert_eq!(counts(&source), expected, "{name}");
        for version in IgesVersion::ALL {
            let label = format!("{name} at {version:?}");
            let (losses, read) = written_and_read(&source, version);
            assert_eq!(counts(read.ir()), expected, "{label}: {losses:#?}");
            assert_eq!(
                read.ir().geometry.bodies[0].kind,
                BodyKind::Solid,
                "{label}"
            );
            assert_eq!(
                charged(&losses, "iges/writer.solid-unjoined").len(),
                usize::from(LEGACY.contains(&version)),
                "{label}: {losses:#?}"
            );
            measures_agree(&label, &source, read.ir())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }
}

/// A sheet with one face keeps its body, its face, its loops and its measured
/// geometry at every target.
#[test]
fn every_target_reads_a_one_face_sheet_back() {
    for (name, bytes, loops) in [
        ("trimmed plane", trimmed_plane_file(), 1),
        ("annulus", trimmed_plane_with_inner_loop_file(), 2),
        ("bounded plane", bounded_plane_file(), 1),
        ("open shell", explicit_open_shell_file(), 1),
    ] {
        let source = decode(bytes);
        for version in IgesVersion::ALL {
            let label = format!("{name} at {version:?}");
            let (losses, read) = written_and_read(source.ir(), version);
            let geometry = &read.ir().geometry;
            assert_eq!(geometry.bodies.len(), 1, "{label}: {losses:#?}");
            assert_eq!(geometry.faces.len(), 1, "{label}: {losses:#?}");
            assert_eq!(geometry.loops.len(), loops, "{label}: {losses:#?}");
            measures_agree(&label, source.ir(), read.ir())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }
}

/// A sheet beside a solid keeps its body and its face from IGES 5.1 on. A
/// version without the open shell writes the sheet as a trimmed surface and
/// the solid as a B-rep in one file.
#[test]
fn a_sheet_beside_a_solid_reads_back_where_solids_are_defined() {
    let source = beside(
        decode(explicit_open_shell_file()).ir().clone(),
        unit_cube().expect("the cube"),
    );
    for version in [IgesVersion::V5_1, IgesVersion::V5_2, IgesVersion::V5_3] {
        let label = format!("{version:?}");
        let (losses, read) = written_and_read(&source, version);
        let geometry = &read.ir().geometry;
        assert_eq!(geometry.faces.len(), 7, "{label}: {losses:#?}");
        let mut kinds = geometry
            .bodies
            .iter()
            .map(|body| body.kind == BodyKind::Solid)
            .collect::<Vec<_>>();
        kinds.sort_unstable();
        assert_eq!(kinds, [false, true], "{label}: {losses:#?}");
        assert!(holds(&read, 186), "{label}");
        assert_eq!(holds(&read, 144), version != IgesVersion::V5_3, "{label}");
        for entity in entity_forms(&read) {
            assert!(defined(version, entity), "{label}: {entity:?}");
        }
        measures_agree(&label, &source, read.ir())
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        assert_valid_model(read.ir());
    }
}

/// The points of the only edge of `ir` at even steps of its range.
#[track_caller]
fn edge_points(ir: &CadIr, label: &str) -> Vec<Point3> {
    let [edge] = ir.geometry.edges.as_slice() else {
        panic!("{label}: one edge, not {}", ir.geometry.edges.len());
    };
    let curve_id = edge.curve().expect("the edge has a curve");
    let [start, end] = edge.param_range().expect("the edge has a range").get();
    let curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *curve_id)
        .expect("the curve of the edge");
    (0..=8)
        .map(|step| {
            let parameter = start + (end - start) * f64::from(step) / 8.0;
            curve_point(EvaluationAdmission::Standard, &curve.geometry, parameter)
                .unwrap_or_else(|error| panic!("{label}: {error:?}"))
                .get()
        })
        .collect()
}

/// A wire of one curve keeps its curve at every target.
#[test]
fn every_target_reads_a_curve_back() {
    let fixtures = fixtures();
    for name in [
        "line",
        "weighted_line",
        "units_data",
        "conic_ellipse",
        "conic_parabola",
        "copious_linear_path",
        "nurbs_curve",
        "parametric_spline_curve",
    ] {
        let source = decode(fixtures[name].clone());
        let expected = edge_points(source.ir(), name);
        for version in IgesVersion::ALL {
            let label = format!("{name} at {version:?}");
            let (losses, read) = written_and_read(source.ir(), version);
            assert_eq!(counts(read.ir()), [1, 0, 1], "{label}: {losses:#?}");
            for (point, expected) in edge_points(read.ir(), &label).iter().zip(&expected) {
                assert!(
                    point.distance(*expected) <= EPS_ROUND_TRIP_MM,
                    "{label}: {point:?} is not {expected:?}"
                );
            }
        }
    }
}

/// The points of the first surface of `result`, a NURBS surface, on an even
/// grid over its domain.
#[track_caller]
fn surface_points(result: &DecodeResult) -> Vec<Point3> {
    let surface = first_nurbs_surface(result);
    let along = |knots: &[f64], degree: u32, step: u32| {
        let degree = usize::try_from(degree).expect("a small degree");
        let (start, end) = (knots[degree], knots[knots.len() - 1 - degree]);
        start + (end - start) * f64::from(step) / 4.0
    };
    (0..=4)
        .flat_map(|row| (0..=4).map(move |column| (row, column)))
        .map(|(row, column)| {
            nurbs_surface_at(
                surface,
                along(surface.u_knots(), surface.u_degree(), row),
                along(surface.v_knots(), surface.v_degree(), column),
            )
            .expect("a point of the surface")
        })
        .collect()
}

/// A free surface keeps its geometry at every target.
#[test]
fn every_target_reads_a_free_surface_back() {
    let fixtures = fixtures();
    for name in ["nurbs_surface", "parametric_spline_surface"] {
        let source = decode(fixtures[name].clone());
        let expected = surface_points(&source);
        for version in IgesVersion::ALL {
            let (_, read) = written_and_read(source.ir(), version);
            for (point, expected) in surface_points(&read).iter().zip(&expected) {
                assert!(
                    point.distance(*expected) <= EPS_ROUND_TRIP_MM,
                    "{name} at {version:?}: {point:?} is not {expected:?}"
                );
            }
        }
    }
    let plane = |result: &DecodeResult| {
        let Some(SolvedSurfaceGeometry::Plane(plane)) =
            result.ir().geometry.surfaces[0].geometry.solved()
        else {
            panic!("a plane carrier");
        };
        (plane.origin().get(), *plane.frame().axis().as_raw())
    };
    let source = decode(fixtures["plane"].clone());
    let (origin, normal) = plane(&source);
    for version in IgesVersion::ALL {
        let (_, read) = written_and_read(source.ir(), version);
        let (read_origin, read_normal) = plane(&read);
        let offset = read_origin.vector_from(origin);
        assert!(offset.dot(normal).abs() <= EPS_ROUND_TRIP_MM, "{version:?}");
        assert!(
            read_normal.cross(normal).norm() <= EPS_ROUND_TRIP_MM,
            "{version:?}"
        );
    }
}

/// A sphere whose only loop is its pole is written as a trimmed surface
/// without loops before IGES 5.3, and the omitted vertex use is charged.
#[test]
fn every_target_reads_a_sphere_with_a_vertex_loop_back() {
    let source = decode(explicit_vertex_loop_file());
    let face = source.ir().geometry.faces[0].id.to_string();
    for version in IgesVersion::ALL {
        let (losses, read) = written_and_read(source.ir(), version);
        assert_eq!(
            read.ir().geometry.faces.len(),
            1,
            "{version:?}: {losses:#?}"
        );
        let omitted = charged(&losses, "iges/writer.vertex-loop-omitted");
        if version == IgesVersion::V5_3 {
            assert!(omitted.is_empty(), "{losses:#?}");
        } else {
            assert_eq!(omitted.len(), 1, "{version:?}: {losses:#?}");
            assert!(omitted[0].contains(&face), "{version:?}: {omitted:?}");
        }
    }
}

/// `ir` with its vertex loop as a ring over one edge on a point curve.
fn with_a_point_edge(ir: &CadIr) -> CadIr {
    let mut ir = ir.clone();
    let geometry = &mut ir.geometry;
    let LoopBoundary::Vertex { vertex, pcurves } = geometry.loops[0].boundary.clone() else {
        panic!("the loop is one vertex");
    };
    let point = (geometry.vertices.iter())
        .find(|stated| stated.id == vertex)
        .and_then(|stated| (geometry.points.iter()).find(|point| point.id == stated.point))
        .expect("the vertex has a point")
        .position();
    let curve = CurveId::mint("test:pole:curve#0").expect("identity");
    let edge = EdgeId::mint("test:pole:edge#0").expect("identity");
    let coedge = CoedgeId::mint("test:pole:coedge#0").expect("identity");
    geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(DegenerateCurve::new(point))),
    ));
    geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(vertex.clone(), vertex)),
        ..Edge::new(edge.clone(), EdgeCarrier::unbounded(Some(curve)))
    });
    geometry.coedges.push(Coedge {
        pcurves,
        ..Coedge::new(
            coedge.clone(),
            geometry.loops[0].id.clone(),
            edge,
            coedge.clone(),
            Sense::Forward,
        )
    });
    geometry.loops[0].boundary = LoopBoundary::Ring(LoopRing::single(coedge));
    ir
}

/// An edge on a point curve at the pole of a sphere states what the vertex
/// loop there states, so both give the same faces, loops and body kinds.
#[test]
fn every_target_writes_a_point_edge_as_the_vertex_loop_it_states() {
    for kind in [BodyKind::Sheet, BodyKind::Solid] {
        let mut stated = decode(explicit_vertex_loop_file()).ir().clone();
        for body in &mut stated.geometry.bodies {
            body.kind = kind;
        }
        let ring = with_a_point_edge(&stated);
        for version in IgesVersion::ALL {
            let (_, expected) = written_and_read(&stated, version);
            let (losses, read) = written_and_read(&ring, version);
            for code in ["solid-open", "face-omitted", "body-omitted"] {
                let charges = charged(&losses, &format!("iges/writer.{code}"));
                assert!(charges.is_empty(), "{version:?}: {charges:?}");
            }
            let (read, expected) = (&read.ir().geometry, &expected.ir().geometry);
            assert_eq!(read.faces, expected.faces, "{version:?}");
            assert_eq!(read.loops, expected.loops, "{version:?}");
            assert_eq!(read.bodies, expected.bodies, "{version:?}");
            assert_eq!(read.curves, expected.curves, "{version:?}");
        }
    }
}

/// A solid cone: a disk of [`CYLINDER_RADIUS`] in `z = 0` and a side face
/// whose loops are the circle and the vertex loop of the apex at
/// `z = CYLINDER_HEIGHT`.
fn solid_cone() -> CadIr {
    let mut ir = solid_cylinder();
    let keyed = |id: &str, key: &str| id.ends_with(&format!("#{key}"));
    let geometry = &mut ir.geometry;
    geometry
        .faces
        .retain(|face| !keyed(face.id.as_str(), "top"));
    geometry
        .surfaces
        .retain(|surface| !keyed(surface.id.as_str(), "top"));
    geometry
        .edges
        .retain(|edge| keyed(edge.id.as_str(), "bottom"));
    geometry
        .curves
        .retain(|curve| keyed(curve.id.as_str(), "bottom"));
    geometry.coedges.retain(|coedge| {
        keyed(coedge.id.as_str(), "bottom") || keyed(coedge.id.as_str(), "side-bottom")
    });
    let side = geometry
        .surfaces
        .iter_mut()
        .find(|surface| keyed(surface.id.as_str(), "side"))
        .expect("the side support");
    side.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, CYLINDER_HEIGHT),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.0,
            1.0,
            (CYLINDER_RADIUS / CYLINDER_HEIGHT).atan(),
        )
        .expect("a cone"),
    ));
    let apex = geometry
        .points
        .iter_mut()
        .find(|point| keyed(point.id.as_str(), "top"))
        .expect("the apex point");
    *apex = Point::new(
        apex.id.clone(),
        FinitePoint3::new(Point3::new(0.0, 0.0, CYLINDER_HEIGHT)).expect("a finite point"),
        None,
    );
    let apex_vertex = geometry
        .vertices
        .iter()
        .find(|vertex| keyed(vertex.id.as_str(), "top"))
        .expect("the apex vertex")
        .id
        .clone();
    let circle = geometry
        .coedges
        .iter()
        .find(|coedge| keyed(coedge.id.as_str(), "side-bottom"))
        .expect("the circle use")
        .id
        .clone();
    let mut loops = Vec::new();
    for loop_ in &mut geometry.loops {
        if keyed(loop_.id.as_str(), "side") {
            loop_
                .replace_ring(vec![circle.clone()], Vec::new())
                .expect("a ring");
            loops.push(loop_.id.clone());
        } else if keyed(loop_.id.as_str(), "top") {
            loop_.boundary = LoopBoundary::Vertex {
                vertex: apex_vertex.clone(),
                pcurves: Vec::new(),
            };
            loops.push(loop_.id.clone());
        }
    }
    let side = geometry
        .faces
        .iter_mut()
        .find(|face| keyed(face.id.as_str(), "side"))
        .expect("the side face");
    side.loops = FaceLoops::unspecified(loops);
    let side = side.id.clone();
    for loop_ in &mut geometry.loops {
        if keyed(loop_.id.as_str(), "top") {
            loop_.face = side.clone();
        }
    }
    ir.finalize();
    ir
}

/// A vertex loop does not keep the faces of its document out of an IGES 4.0
/// or 5.0 file: the cone reaches its apex without it.
#[test]
fn a_cone_with_an_apex_loop_keeps_its_faces_at_every_target() {
    let source = solid_cone();
    for version in IgesVersion::ALL {
        let (losses, read) = written_and_read(&source, version);
        assert_eq!(
            read.ir().geometry.faces.len(),
            2,
            "{version:?}: {losses:#?}"
        );
        assert!(
            charged(&losses, "iges/writer.face-omitted").is_empty(),
            "{version:?}: {losses:#?}"
        );
        assert_eq!(
            charged(&losses, "iges/writer.vertex-loop-omitted").len(),
            usize::from(LEGACY.contains(&version)),
            "{version:?}: {losses:#?}"
        );
    }
}

/// IGES 4.0 defines no Type 143. A face with unclassified loops is written as
/// a Type 144 whose outer loop encloses the other ones, and the assumption is
/// charged.
#[test]
fn iges_4_0_writes_a_face_with_unclassified_loops_as_a_trimmed_surface() {
    let mut annulus = decode(trimmed_plane_with_inner_loop_file()).ir().clone();
    let face = &mut annulus.geometry.faces[0];
    let mut loops = face.loops.stated().cloned().collect::<Vec<_>>();
    loops.reverse();
    face.loops = FaceLoops::unspecified(loops);
    for (name, source, inner_loops) in [
        ("square", decode(bounded_plane_file()).ir().clone(), 0),
        ("annulus", annulus, 1),
    ] {
        let (losses, read) = written_and_read(&source, IgesVersion::V4_0);
        assert_eq!(
            charged(&losses, "iges/writer.loop-classification-assumed").len(),
            1,
            "{name}: {losses:#?}"
        );
        assert!(holds(&read, 144), "{name}");
        let [face] = read.ir().geometry.faces.as_slice() else {
            panic!("{name}: one face: {losses:#?}");
        };
        let Some(FaceBoundary::Classified { inner, .. }) = face.loops.boundary() else {
            panic!("{name}: the loops are classified");
        };
        assert_eq!(inner.len(), inner_loops, "{name}");
        measures_agree(name, &source, read.ir()).unwrap_or_else(|error| panic!("{name}: {error}"));

        let (losses, read) = written_and_read(&source, IgesVersion::V5_0);
        assert!(
            charged(&losses, "iges/writer.loop-classification-assumed").is_empty(),
            "{name}: {losses:#?}"
        );
        assert!(holds(&read, 143), "{name}");
    }
}

/// IGES 4.0 Table 3 admits Entity Use Flag 00 only for a Type 102, and later
/// versions mark a parameter curve 05. Neither form is noncanonical where it
/// is written.
#[test]
fn a_composite_parameter_curve_states_the_use_flag_of_its_version() {
    let source = decode(explicit_open_shell_file());
    for version in [
        IgesVersion::V4_0,
        IgesVersion::V5_0,
        IgesVersion::V5_1,
        IgesVersion::V5_2,
    ] {
        let (_, read) = written_and_read(source.ir(), version);
        assert!(holds(&read, 102), "{version:?}");
        assert!(holds(&read, 142), "{version:?}");
        let losses = &read.report().losses;
        assert!(
            charged(losses, "iges/directory.metadata-noncanonical").is_empty(),
            "{version:?}: {losses:#?}"
        );
    }
}

/// A Type 102 of IGES 4.0 has at least two constituents, so the writer
/// replaces a composite of one constituent with that constituent.
#[test]
fn iges_4_0_writes_the_lone_constituent_of_a_composite_curve() {
    let mut ir = decode(composite_curve_with_join_gap(0.001_001))
        .ir()
        .clone();
    let segments = ir
        .geometry
        .curves
        .iter_mut()
        .find_map(|curve| match &mut curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => {
                Some(segments)
            }
            _ => None,
        })
        .expect("the fixture has a composite curve");
    let left_out = segments[1].curve.clone();
    *segments =
        CompositeCurveSegments::try_from(vec![segments[0].clone()]).expect("one constituent");
    // The free edge ends where the second constituent did, so the curve stands alone.
    let geometry = &mut ir.geometry;
    geometry.curves.retain(|curve| curve.id != left_out);
    geometry.bodies.clear();
    geometry.regions.clear();
    geometry.shells.clear();
    geometry.edges.clear();
    geometry.vertices.clear();
    geometry.points.clear();

    let (losses, read) = written_and_read(&ir, IgesVersion::V4_0);
    assert!(!holds(&read, 102), "{losses:#?}");
    assert!(holds(&read, 110), "{losses:#?}");
    assert!(
        charged(&losses, "iges/writer.free-geometry-omitted").is_empty(),
        "{losses:#?}"
    );
    assert_valid_model(read.ir());

    let (losses, read) = written_and_read(&ir, IgesVersion::V5_0);
    assert!(holds(&read, 102), "{losses:#?}");
}
