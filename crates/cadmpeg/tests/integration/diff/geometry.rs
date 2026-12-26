// SPDX-License-Identifier: Apache-2.0
//! `diff --geometry`: ID-free comparison of measured bodies, with
//! expectations from the comparison rules in `docs/measurement.md`.

use cadmpeg_core::serde_erase::json;
#[cfg(any(feature = "step", feature = "fcstd"))]
use std::path::Path;
#[cfg(feature = "step")]
use std::path::PathBuf;

use cadmpeg_ir::examples::unit_cube;
use serde_json::Value;
use tempfile::tempdir;

use crate::binary_support::{cadmpeg, success_json};
use crate::support::{cube_fixture, fixture};

#[cfg(any(feature = "step", feature = "fcstd"))]
fn geometry_json(a: &str, b: &str) -> (Option<i32>, Value) {
    let output = cadmpeg()
        .args(["diff", a, b, "--geometry", "--json"])
        .output()
        .unwrap();
    let report = json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    (output.status.code(), report)
}

#[cfg(feature = "step")]
fn measure_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/measure")
        .join(name)
}

#[cfg(feature = "step")]
#[test]
fn geometry_diff_round_trip_agrees() {
    let dir = tempdir().unwrap();
    let source = measure_fixture("measure_cylinder_solid.p21");
    let written = dir.path().join("rt.step");
    cadmpeg()
        .args(["convert", source.to_str().unwrap(), "-o"])
        .arg(&written)
        .args(["--to", "step:ap242-e3"])
        .assert()
        .success();
    let (code, report) = geometry_json(source.to_str().unwrap(), written.to_str().unwrap());
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["different"], false);
    let comparison = &report["geometry"]["comparison"];
    assert_eq!(comparison["verdict"], "agree");
    assert_eq!(comparison["placement"]["a"], "trivial");
    assert_eq!(comparison["placement"]["b"], "trivial");
    assert_eq!(comparison["pairs"].as_array().unwrap().len(), 1);
    assert!(report["diff"].is_object());
    assert!(report["source_fidelity"].is_object());
}

#[cfg(all(feature = "step", feature = "iges"))]
fn step_export_loss_codes(source: &Path, written: &Path, report: &Path) -> Vec<String> {
    cadmpeg()
        .args(["convert", source.to_str().unwrap(), "-o"])
        .arg(written)
        .arg("--report")
        .arg(report)
        .assert()
        .success();
    let report: Value = json::from_slice(&std::fs::read(report).unwrap()).unwrap();
    report["export"]["losses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|loss| loss["code"]["value"]["code"].as_str().unwrap().to_owned())
        .collect()
}

#[cfg(all(feature = "step", feature = "iges"))]
#[test]
fn iges_implicit_outer_face_keeps_its_domain_in_step() {
    const UNWRITABLE: &str = "topology.face-implicit-outer-bound-unwritable";
    let dir = tempdir().unwrap();

    let plane = measure_fixture("measure_implicit_outer_plane.igs");
    let written = dir.path().join("plane.step");
    let codes = step_export_loss_codes(&plane, &written, &dir.path().join("plane.json"));
    assert!(codes.iter().any(|code| code == UNWRITABLE));
    let text = std::fs::read_to_string(&written).unwrap();
    assert!(!text.contains("ADVANCED_FACE"));

    let patch = measure_fixture("measure_implicit_outer_bspline.igs");
    let written = dir.path().join("patch.step");
    let codes = step_export_loss_codes(&patch, &written, &dir.path().join("patch.json"));
    assert!(!codes.iter().any(|code| code == UNWRITABLE));
    let (code, report) = geometry_json(patch.to_str().unwrap(), written.to_str().unwrap());
    assert_eq!(code, Some(0));
    let comparison = &report["geometry"]["comparison"];
    assert_eq!(comparison["verdict"], "agree");
    assert_eq!(comparison["pairs"].as_array().unwrap().len(), 1);
}

#[cfg(feature = "step")]
#[test]
fn geometry_diff_detects_moved_body() {
    let dir = tempdir().unwrap();
    let source = measure_fixture("measure_cylinder_solid.p21");
    let text = std::fs::read_to_string(&source).unwrap();
    let moved_text = text
        .replace(
            "#10=CARTESIAN_POINT('',(0.,0.,0.));",
            "#10=CARTESIAN_POINT('',(1.,0.,0.));",
        )
        .replace(
            "#11=CARTESIAN_POINT('',(0.,0.,30.));",
            "#11=CARTESIAN_POINT('',(1.,0.,30.));",
        )
        .replace(
            "#20=CARTESIAN_POINT('',(10.,0.,0.));",
            "#20=CARTESIAN_POINT('',(11.,0.,0.));",
        )
        .replace(
            "#21=CARTESIAN_POINT('',(10.,0.,30.));",
            "#21=CARTESIAN_POINT('',(11.,0.,30.));",
        );
    assert_ne!(moved_text, text);
    let moved = dir.path().join("moved.p21");
    std::fs::write(&moved, moved_text).unwrap();
    let (code, report) = geometry_json(source.to_str().unwrap(), moved.to_str().unwrap());
    assert_eq!(code, Some(1));
    let comparison = &report["geometry"]["comparison"];
    assert_eq!(comparison["verdict"], "disagree");
    assert_eq!(comparison["unmatched_a"], cadmpeg_core::json!([]));
    assert_eq!(comparison["unmatched_b"], cadmpeg_core::json!([]));
    let pair = &comparison["pairs"][0];
    assert_eq!(pair["a"], "step:data:body#71");
    assert_eq!(pair["pairing"], "signature");
    assert!(pair["quantities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["quantity"] == "bbox.min.x" && row["agrees"] == false));
    let row = |quantity: &str| {
        comparison["document"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["quantity"] == quantity)
            .unwrap_or_else(|| panic!("document row {quantity}"))
            .clone()
    };
    assert_eq!(row("area")["agrees"], true);
    assert_eq!(row("closed_volume")["agrees"], true);
    assert_eq!(row("bbox.min.x")["agrees"], false);
}

#[cfg(feature = "step")]
fn shifted_x(text: &str, dx: f64) -> String {
    const POINT: &str = "CARTESIAN_POINT('',(";
    text.lines()
        .map(|line| {
            let Some(start) = line.find(POINT).map(|at| at + POINT.len()) else {
                return line.to_owned();
            };
            let end = start + line[start..].find(',').expect("a coordinate list");
            let x: f64 = line[start..end].parse().expect("a coordinate");
            format!("{}{:?}{}", &line[..start], x + dx, &line[end..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(feature = "step")]
#[test]
fn geometry_diff_detects_a_moved_signature_body() {
    let dir = tempdir().unwrap();
    let source = measure_fixture("measure_plane_islands.p21");
    let text = std::fs::read_to_string(&source).unwrap();
    let moved = dir.path().join("moved.p21");
    std::fs::write(&moved, shifted_x(&text, 100.0)).unwrap();
    let (code, report) = geometry_json(source.to_str().unwrap(), source.to_str().unwrap());
    assert_eq!(code, Some(0), "{report:#}");
    let comparison = &report["geometry"]["comparison"];
    assert_eq!(comparison["verdict"], "agree");
    let rows = comparison["pairs"][0]["quantities"].as_array().unwrap();
    assert!(rows.iter().all(
        |row| row["quantity"].as_str().unwrap().starts_with("signature.")
            || row["quantity"] == "surface_distance"
    ));
    assert!(rows
        .iter()
        .any(|row| row["quantity"] == "signature.vertex_box.min.x" && row["agrees"] == true));
    let (code, report) = geometry_json(source.to_str().unwrap(), moved.to_str().unwrap());
    assert_eq!(code, Some(1), "{report:#}");
    let comparison = &report["geometry"]["comparison"];
    assert_eq!(comparison["verdict"], "disagree");
    assert_eq!(comparison["pairs"][0]["pairing"], "signature");
    assert!(comparison["pairs"][0]["quantities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["quantity"] == "signature.vertex_box.min.x" && row["agrees"] == false));
}

/// Each `FreeCAD` corpus file against itself. Identical documents give
/// identical rows, so nothing disagrees and no body is unmatched. A body
/// whose faces lie on procedural carriers without an admitted cache
/// (`Sweep`) has no comparable quantity, so the document's union box is
/// not compared either; a datum has no body (§6.2). A document whose
/// occurrences place bodies
/// (`core_design_product`) compares its instances; its faces on placed
/// carriers tessellate, so it agrees. Faces that cannot be tessellated
/// make the surface comparison inconclusive.
#[cfg(feature = "fcstd")]
#[test]
fn geometry_diff_self_comparison() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/freecad_fcstd/fixtures");
    for (file, verdict, unmeasured, causes) in [
        (
            "core_operations.FCStd",
            "inconclusive",
            &["#Sweep:"][..],
            &[
                "compare.unavailable",
                "compare.unmeasured-body",
                "compare.incomplete-decode",
            ][..],
        ),
        (
            "geometry_topology.FCStd",
            "inconclusive",
            &[][..],
            &["compare.surface-unverified"][..],
        ),
        ("core_design_product.FCStd", "agree", &[][..], &[][..]),
    ] {
        let path = corpus.join(file);
        let (code, report) = geometry_json(path.to_str().unwrap(), path.to_str().unwrap());
        let comparison = &report["geometry"]["comparison"];
        assert_eq!(comparison["verdict"], verdict, "{file}");
        assert_eq!(code, Some(i32::from(verdict != "agree")), "{file}");
        assert_eq!(
            comparison["inconclusive_causes"],
            cadmpeg_core::json!(causes),
            "{file}"
        );
        assert!(comparison["unmatched_a"].as_array().unwrap().is_empty());
        assert!(comparison["unmatched_b"].as_array().unwrap().is_empty());
        let names: Vec<&str> = comparison["unmeasured_a"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap())
            .collect();
        assert_eq!(names.len(), unmeasured.len(), "{file}: {names:?}");
        for needle in unmeasured {
            assert!(
                names.iter().any(|id| id.contains(needle)),
                "{file}: {needle}"
            );
        }
        let rows = comparison["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|pair| pair["quantities"].as_array().unwrap().iter())
            .chain(comparison["document"].as_array().unwrap().iter());
        for row in rows {
            assert_ne!(row["agrees"], false, "{file}: {row:#}");
        }
    }
}

#[test]
fn geometry_diff_tsv() {
    let dir = tempdir().unwrap();
    let cube = cube_fixture(dir.path(), "cube.cadir.json");
    let output = cadmpeg()
        .args(["diff"])
        .arg(&cube)
        .arg(&cube)
        .args(["--geometry", "--tsv"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8(output.stdout).unwrap();
    let header = text.lines().next().unwrap();
    assert_eq!(
        header,
        "a\tb\tquantity\tunit\tvalue_a\tvalue_b\tdifference\ttolerance\trule\tagrees"
    );
    assert!(text
        .lines()
        .any(|line| line.starts_with("document\tdocument\tbody_count\t")));
    let path = dir.path().join("diff.json");
    let with_report = cadmpeg()
        .arg("diff")
        .arg(&cube)
        .arg(&cube)
        .args(["--geometry", "--tsv", "--report"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(with_report.status.code(), Some(0));
    assert_eq!(with_report.stdout, text.as_bytes());
    let report: Value = json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert!(report["diff"].is_object());
    assert_eq!(report.get("source_fidelity"), Some(&Value::Null));
    assert!(report["geometry"]["comparison"].is_object());
    cadmpeg()
        .args(["diff"])
        .arg(&cube)
        .arg(&cube)
        .arg("--tsv")
        .assert()
        .code(2);
    cadmpeg()
        .args(["diff"])
        .arg(&cube)
        .arg(&cube)
        .args(["--geometry", "--tsv", "--json"])
        .assert()
        .code(2);
}

#[test]
fn geometry_diff_marks_signature_pairs() {
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::units::FiniteVector3;

    let dir = tempdir().unwrap();
    let ir = unit_cube().expect("unit cube fixture is admitted");
    let mut moved = ir.clone();
    let shift = FiniteVector3::new(Vector3::new(5.0, 0.0, 0.0)).expect("finite");
    moved.geometry.bodies[0].transform = Some(Transform::identity().with_translation(shift));
    let cube = fixture(dir.path(), "cube.cadir.json", &ir);
    let moved = fixture(dir.path(), "moved.cadir.json", &moved);
    let run = |extra: &[&str]| {
        cadmpeg()
            .args(["diff"])
            .arg(&cube)
            .arg(&moved)
            .arg("--geometry")
            .args(extra)
            .output()
            .unwrap()
    };
    let text = run(&[]);
    assert_eq!(text.status.code(), Some(1));
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(
        text.lines()
            .any(|line| line.starts_with("  pair ") && line.ends_with(" (signature)")),
        "{text}"
    );
    assert!(!text.contains("unmatched"), "{text}");
    let tsv = String::from_utf8(run(&["--tsv"]).stdout).unwrap();
    assert!(
        tsv.lines()
            .any(|line| line.split('\t').nth(2) == Some("signature_pair")),
        "{tsv}"
    );
    let report: Value = json::from_slice(&run(&["--json"]).stdout).unwrap();
    let comparison = &report["geometry"]["comparison"];
    assert_eq!(comparison["verdict"], "disagree");
    assert_eq!(comparison["pairs"][0]["pairing"], "signature");
    assert!(comparison["pairs"][0]["quantities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["quantity"] == "surface_distance" && row["agrees"] == false));
}

#[test]
fn geometry_diff_rejects_container_only() {
    let dir = tempdir().unwrap();
    let cube = cube_fixture(dir.path(), "cube.cadir.json");
    cadmpeg()
        .args(["diff"])
        .arg(&cube)
        .arg(&cube)
        .args(["--geometry", "--container-only"])
        .assert()
        .code(2);
    cadmpeg()
        .args(["diff"])
        .arg(&cube)
        .arg(&cube)
        .args(["--geometry", "--geometry-tolerance", "1.5"])
        .assert()
        .code(2);
}

#[test]
fn id_diff_report_has_no_geometry_member() {
    let dir = tempdir().unwrap();
    let cube = cube_fixture(dir.path(), "cube.cadir.json");
    let report = success_json(cadmpeg().args(["diff"]).arg(&cube).arg(&cube).arg("--json"));
    let mut keys: Vec<&str> = report
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "command",
            "diff",
            "different",
            "generator",
            "inputs",
            "ir_version",
            "refusal",
            "source_fidelity",
            "status",
            "verdict"
        ]
    );
}

fn polyhedron(points: &[[f64; 3]], faces: &[Vec<usize>]) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::{
        derive_reference_direction, Curve, CurveGeometry, SolvedCurveGeometry,
        SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
        VertexId,
    };
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
        LoopRing, Point, Region, Sense, Shell, Vertex,
    };
    use cadmpeg_ir::units::FinitePoint3;
    use std::collections::HashMap;
    macro_rules! id {
        ($ty:ident, $kind:literal, $n:expr) => {
            $ty::compose(
                &cadmpeg_ir::identity_namespace!("test", "polyhedron", $kind),
                $n,
            )
        };
    }
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    for (i, p) in points.iter().enumerate() {
        let point = Point3::new(p[0], p[1], p[2]);
        ir.geometry.points.push(Point::new(
            id!(PointId, "point", i),
            FinitePoint3::new(point).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id!(VertexId, "vertex", i),
            point: id!(PointId, "point", i),
            tolerance: None,
        });
    }
    let mut edges = HashMap::new();
    let mut partners: HashMap<usize, Vec<CoedgeId>> = HashMap::new();
    let mut coedge_index = 0;
    for (face_index, face) in faces.iter().enumerate() {
        let point = |i: usize| Point3::new(points[i][0], points[i][1], points[i][2]);
        let origin = point(face[0]);
        let normal = point(face[1])
            .vector_from(origin)
            .cross(point(face[2]).vector_from(origin))
            .unit()
            .unwrap();
        let surface = id!(SurfaceId, "surface", face_index);
        let loop_id = id!(LoopId, "loop", face_index);
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    origin,
                    normal,
                    derive_reference_direction(normal),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let mut ring = Vec::new();
        for i in 0..face.len() {
            let a = face[i];
            let b = face[(i + 1) % face.len()];
            let key = (a.min(b), a.max(b));
            let edge_index = *edges.entry(key).or_insert_with(|| {
                let index = ir.geometry.edges.len();
                let direction = point(key.1).vector_from(point(key.0));
                let length = direction.norm();
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: id!(CurveId, "curve", index),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                            point(key.0),
                            direction.scale(1.0 / length),
                        )
                        .unwrap(),
                    )),
                    source_object: None,
                });
                ir.geometry.edges.push(Edge {
                    id: id!(EdgeId, "edge", index),
                    carrier: EdgeCarrier::new(
                        Some(id!(CurveId, "curve", index)),
                        Some([0.0, length]),
                    )
                    .unwrap(),
                    ends: Some(EdgeEnds::new(
                        id!(VertexId, "vertex", key.0),
                        id!(VertexId, "vertex", key.1),
                    )),
                    tolerance: None,
                });
                index
            });
            let coedge = id!(CoedgeId, "coedge", coedge_index);
            coedge_index += 1;
            ir.geometry.coedges.push(Coedge {
                id: coedge.clone(),
                owner_loop: loop_id.clone(),
                edge: id!(EdgeId, "edge", edge_index),
                radial_next: coedge.clone(),
                sense: if a == key.0 {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
                pcurves: Vec::new(),
                use_curve: None,
            });
            partners.entry(edge_index).or_default().push(coedge.clone());
            ring.push(coedge);
        }
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: id!(FaceId, "face", face_index),
            boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap()),
        });
        ir.geometry.faces.push(Face {
            id: id!(FaceId, "face", face_index),
            shell: id!(ShellId, "shell", 0_usize),
            surface,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(vec![loop_id]),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    for coedge in &mut ir.geometry.coedges {
        let pair = partners
            .values()
            .find(|pair| pair.contains(&coedge.id))
            .unwrap();
        assert_eq!(pair.len(), 2);
        coedge.radial_next = pair.iter().find(|id| **id != coedge.id).unwrap().clone();
    }
    ir.geometry.shells.push(Shell::new(
        id!(ShellId, "shell", 0_usize),
        id!(RegionId, "region", 0_usize),
    ));
    ir.geometry.regions.push(Region::new(
        id!(RegionId, "region", 0_usize),
        id!(BodyId, "body", 0_usize),
        vec![id!(ShellId, "shell", 0_usize)],
    ));
    ir.geometry.bodies.push(Body {
        unstated: None,
        id: id!(BodyId, "body", 0_usize),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
    });
    cadmpeg_ir::examples::add_document_root(&mut ir);
    ir.finalize();
    ir
}

fn prism(profile: &[[f64; 2]]) -> cadmpeg_ir::document::CadIr {
    let n = profile.len();
    let points: Vec<[f64; 3]> = [0.0, 10.0]
        .into_iter()
        .flat_map(|z| profile.iter().map(move |p| [p[0], p[1], z]))
        .collect();
    let mut faces = vec![(0..n).rev().collect(), (n..2 * n).collect()];
    faces.extend((0..n).map(|i| vec![i, (i + 1) % n, (i + 1) % n + n, i + n]));
    polyhedron(&points, &faces)
}

fn assert_surface_comparison(
    a: &cadmpeg_ir::document::CadIr,
    b: &cadmpeg_ir::document::CadIr,
    verdict: &str,
) -> Value {
    let dir = tempdir().unwrap();
    let a = fixture(dir.path(), "a.cadir.json", a);
    let b = fixture(dir.path(), "b.cadir.json", b);
    let output = cadmpeg()
        .args(["diff"])
        .arg(a)
        .arg(b)
        .args(["--geometry", "--json"])
        .output()
        .unwrap();
    let report: Value = json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(
        output.status.code(),
        Some(i32::from(verdict != "agree")),
        "{report:#}"
    );
    let comparison = &report["geometry"]["comparison"];
    assert_eq!(comparison["verdict"], verdict, "{report:#}");
    assert!(
        comparison["pairs"][0]["quantities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["quantity"] == "surface_distance"
                && row["agrees"] == (verdict == "agree")),
        "{report:#}"
    );
    report
}

#[test]
fn geometry_diff_detects_distinct_trimmed_surfaces_with_equal_integrals() {
    let profile = [
        [2., 0.],
        [10., 0.],
        [10., 8.],
        [8., 8.],
        [8., 10.],
        [0., 10.],
        [0., 2.],
        [2., 2.],
    ];
    let rotated: Vec<[f64; 2]> = profile.iter().map(|p| [10. - p[1], p[0]]).collect();
    let a = prism(&profile);
    let b = prism(&rotated);
    assert_eq!(
        (
            a.geometry.faces.len(),
            a.geometry.edges.len(),
            a.geometry.vertices.len()
        ),
        (
            b.geometry.faces.len(),
            b.geometry.edges.len(),
            b.geometry.vertices.len()
        )
    );
    let report = assert_surface_comparison(&a, &b, "disagree");
    for row in report["geometry"]["comparison"]["pairs"][0]["quantities"]
        .as_array()
        .unwrap()
    {
        if row["quantity"] != "surface_distance" {
            assert_eq!(row["agrees"], true, "{row}");
        }
    }
}

#[test]
fn geometry_diff_agrees_when_a_coplanar_face_is_split() {
    let points = [
        [0., 0., 0.],
        [10., 0., 0.],
        [10., 10., 0.],
        [0., 10., 0.],
        [0., 0., 10.],
        [10., 0., 10.],
        [10., 10., 10.],
        [0., 10., 10.],
        [5., 0., 10.],
        [5., 10., 10.],
    ];
    let faces = vec![
        vec![0, 3, 2, 1],
        vec![4, 8, 9, 7],
        vec![8, 5, 6, 9],
        vec![0, 1, 5, 8, 4],
        vec![1, 2, 6, 5],
        vec![2, 3, 7, 9, 6],
        vec![3, 0, 4, 7],
    ];
    let split = polyhedron(&points, &faces);
    assert_eq!(split.geometry.faces.len(), 7);
    assert_surface_comparison(&unit_cube().unwrap(), &split, "agree");
}

#[cfg(feature = "step")]
fn cylinder_ir(radius: f64, height: f64) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let step = format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('solid right circular cylinder'),'2;1');\n\
         FILE_NAME('cylinder.p21','2026-10-22T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg','cadmpeg','');\n\
         FILE_SCHEMA(('AP242_MANIFOLD_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\n\
         ENDSEC;\n\
         DATA;\n\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\n\
         #4=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#1,'distance_accuracy_value','');\n\
         #5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#4)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #10=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #11=CARTESIAN_POINT('',(0.,0.,{height:?}));\n\
         #12=DIRECTION('',(0.,0.,1.));\n\
         #13=DIRECTION('',(1.,0.,0.));\n\
         #14=AXIS2_PLACEMENT_3D('',#10,#12,#13);\n\
         #15=AXIS2_PLACEMENT_3D('',#11,#12,#13);\n\
         #16=CYLINDRICAL_SURFACE('',#14,{radius:?});\n\
         #17=PLANE('',#14);\n\
         #18=PLANE('',#15);\n\
         #20=CARTESIAN_POINT('',({radius:?},0.,0.));\n\
         #21=CARTESIAN_POINT('',({radius:?},0.,{height:?}));\n\
         #22=VERTEX_POINT('',#20);\n\
         #23=VERTEX_POINT('',#21);\n\
         #24=CIRCLE('',#14,{radius:?});\n\
         #25=CIRCLE('',#15,{radius:?});\n\
         #26=VECTOR('',#12,1.);\n\
         #27=LINE('',#20,#26);\n\
         #30=EDGE_CURVE('',#22,#22,#24,.T.);\n\
         #31=EDGE_CURVE('',#23,#23,#25,.T.);\n\
         #32=EDGE_CURVE('',#22,#23,#27,.T.);\n\
         #40=ORIENTED_EDGE('',*,*,#30,.T.);\n\
         #41=ORIENTED_EDGE('',*,*,#32,.T.);\n\
         #42=ORIENTED_EDGE('',*,*,#31,.F.);\n\
         #43=ORIENTED_EDGE('',*,*,#32,.F.);\n\
         #44=EDGE_LOOP('',(#40,#41,#42,#43));\n\
         #45=FACE_OUTER_BOUND('',#44,.T.);\n\
         #46=ADVANCED_FACE('side',(#45),#16,.T.);\n\
         #50=ORIENTED_EDGE('',*,*,#30,.F.);\n\
         #51=EDGE_LOOP('',(#50));\n\
         #52=FACE_OUTER_BOUND('',#51,.T.);\n\
         #53=ADVANCED_FACE('bottom',(#52),#17,.F.);\n\
         #60=ORIENTED_EDGE('',*,*,#31,.T.);\n\
         #61=EDGE_LOOP('',(#60));\n\
         #62=FACE_OUTER_BOUND('',#61,.T.);\n\
         #63=ADVANCED_FACE('top',(#62),#18,.T.);\n\
         #70=CLOSED_SHELL('',(#46,#53,#63));\n\
         #71=MANIFOLD_SOLID_BREP('cylinder',#70);\n\
         #72=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#71),#5);\n\
         ENDSEC;\n\
         END-ISO-10303-21;\n"
    );
    cadmpeg_codec_step::StepCodec::default()
        .decode(
            &mut std::io::Cursor::new(step.into_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode cylinder STEP fixture")
        .ir()
        .clone()
}

#[cfg(feature = "step")]
fn diagonal_transform(sx: f64, sy: f64, sz: f64) -> cadmpeg_ir::transform::Transform {
    cadmpeg_ir::transform::Transform::affine([
        [sx, 0.0, 0.0, 0.0],
        [0.0, sy, 0.0, 0.0],
        [0.0, 0.0, sz, 0.0],
    ])
    .expect("finite diagonal transform")
}

#[cfg(feature = "step")]
fn surface_distance_row(report: &Value) -> &Value {
    report["geometry"]["comparison"]["pairs"][0]["quantities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["quantity"] == "surface_distance")
        .expect("surface_distance row")
}

#[cfg(feature = "step")]
#[test]
fn geometry_diff_agrees_for_scaled_and_reflected_curved_bodies() {
    let reference = cylinder_ir(10.0, 30.0);
    let baseline = assert_surface_comparison(&reference, &reference, "agree");
    let baseline_tol = surface_distance_row(&baseline)["tolerance"]
        .as_f64()
        .unwrap();

    let mut scaled_up = cylinder_ir(1.0, 3.0);
    scaled_up.geometry.bodies[0].transform = Some(diagonal_transform(10.0, 10.0, 10.0));
    let up = assert_surface_comparison(&scaled_up, &reference, "agree");
    let up_tol = surface_distance_row(&up)["tolerance"].as_f64().unwrap();
    assert!(up_tol <= baseline_tol * 2.0, "{up_tol} vs {baseline_tol}");

    let mut scaled_down = cylinder_ir(100.0, 300.0);
    scaled_down.geometry.bodies[0].transform = Some(diagonal_transform(0.1, 0.1, 0.1));
    let down = assert_surface_comparison(&scaled_down, &reference, "agree");
    let down_tol = surface_distance_row(&down)["tolerance"].as_f64().unwrap();
    assert!(
        down_tol <= baseline_tol * 2.0,
        "{down_tol} vs {baseline_tol}"
    );

    let mut reflected = reference.clone();
    reflected.geometry.bodies[0].transform = Some(diagonal_transform(-1.0, 1.0, 1.0));
    assert_surface_comparison(&reflected, &reference, "agree");

    let mut scaled_reflected = cylinder_ir(1.0, 3.0);
    scaled_reflected.geometry.bodies[0].transform = Some(diagonal_transform(-10.0, 10.0, 10.0));
    assert_surface_comparison(&scaled_reflected, &reference, "agree");

    let mut nonuniform_a = cylinder_ir(1.0, 3.0);
    nonuniform_a.geometry.bodies[0].transform = Some(diagonal_transform(10.0, 2.0, 1.0));
    let mut nonuniform_b = cylinder_ir(1.0, 3.0);
    nonuniform_b.geometry.bodies[0].transform = Some(diagonal_transform(-10.0, 2.0, 1.0));
    let dir = tempdir().unwrap();
    let a = fixture(dir.path(), "nu_a.cadir.json", &nonuniform_a);
    let b = fixture(dir.path(), "nu_b.cadir.json", &nonuniform_b);
    let (_, report) = geometry_json(a.to_str().unwrap(), b.to_str().unwrap());
    assert_eq!(surface_distance_row(&report)["agrees"], true, "{report:#}");
}

#[cfg(feature = "step")]
#[test]
fn geometry_diff_disagrees_for_distinct_scaled_curved_bodies() {
    let reference = cylinder_ir(10.0, 30.0);

    let mut distinct = cylinder_ir(1.02, 3.0);
    distinct.geometry.bodies[0].transform = Some(diagonal_transform(10.0, 10.0, 10.0));
    assert_surface_comparison(&distinct, &reference, "disagree");

    let mut nonuniform_a = cylinder_ir(1.0, 3.0);
    nonuniform_a.geometry.bodies[0].transform = Some(diagonal_transform(10.0, 2.0, 1.0));
    let mut nonuniform_b = cylinder_ir(1.0, 3.0);
    nonuniform_b.geometry.bodies[0].transform = Some(diagonal_transform(10.2, 2.0, 1.0));
    assert_surface_comparison(&nonuniform_a, &nonuniform_b, "disagree");
}
